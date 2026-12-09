mod app_id;
mod automatic;
mod custom;

use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use seelen_core::system_state::{
    AppJumpList, JumpListCategory, JumpListCategoryKind, JumpListEntry, JumpListEntrySource,
};
use slu_utils::windows::{Com, WindowsString};
use windows::{
    Win32::{
        Storage::{EnhancedStorage::PKEY_Title, FileSystem::WIN32_FIND_DATAW},
        System::Com::CoTaskMemFree,
        UI::Shell::{
            ApplicationActivationManager, FOLDERID_RoamingAppData, IApplicationActivationManager,
            IShellItemArray, IShellLinkW, PropertiesSystem::IPropertyStore,
            SHCreateShellItemArrayFromShellItem, SHGetNameFromIDList, SIGDN,
            SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY, SLGP_RAWPATH,
        },
    },
    core::Interface,
};

use crate::{
    error::Result,
    platform::shell,
    resources::icon_extractor::{icon_from_file, icon_from_module},
    system_modules::jump_lists::domain::JumpListsSystem,
    utils::constants::SEELEN_COMMON,
    windows_api::WindowsApi,
};

use self::{
    app_id::{candidate_app_ids, crc64_app_id},
    automatic::{read_automatic_destinations, remove_automatic_entry},
    custom::read_custom_destinations,
};

const ICON_CACHE_DIR: &str = "jump-list-icons";

pub struct WindowsJumpLists;

impl JumpListsSystem for WindowsJumpLists {
    fn create() -> Self {
        Self
    }

    fn get_jump_list(&self, path: Option<&Path>, umid: Option<&str>) -> Result<AppJumpList> {
        for app_id in candidate_app_ids(path, umid) {
            let (custom_path, auto_path) = destination_files(&app_id)?;
            let custom = read_custom_destinations(&app_id, &custom_path).ok();
            let known_kind = custom
                .as_ref()
                .and_then(|c| c.known_category)
                .unwrap_or(JumpListCategoryKind::Recent);
            let automatic = read_automatic_destinations(&app_id, &auto_path, known_kind).ok();

            let categories = merge_categories(custom, automatic);
            if !categories.is_empty() {
                return Ok(AppJumpList { categories });
            }
        }
        Ok(AppJumpList::default())
    }

    fn launch_entry(
        &self,
        entry: &JumpListEntry,
        app_path: Option<&Path>,
        app_args: Option<&str>,
        app_umid: Option<&str>,
    ) -> Result<()> {
        let originating_app = resolve_originating_app(app_path, app_args, entry);
        match plan_entry_launch(entry, originating_app.as_ref(), app_umid)
            .ok_or("Jump List entry has no target")?
        {
            LaunchPlan::Execute {
                program,
                args,
                working_dir,
            } => shell::execute(
                &program,
                args.as_deref(),
                working_dir.as_deref().map(Path::new),
                false,
            ),
            LaunchPlan::OriginatingAppUmid { umid, target } => {
                activate_file_for_app(&umid, &target).or_else(|_| shell::open(&target))
            }
            LaunchPlan::ShellOpen { target } => shell::open(&target),
        }
    }

    fn remove_entry(&self, entry: &JumpListEntry) -> Result<()> {
        let JumpListEntrySource::Automatic {
            app_id,
            stream_name,
        } = &entry.source
        else {
            return Err("Only automatic Jump List entries can be removed".into());
        };
        let (_, auto_path) = destination_files(app_id)?;
        remove_automatic_entry(&auto_path, app_id, stream_name)
    }
}

pub(super) struct ExtractedLink {
    pub title: String,
    pub description: Option<String>,
    pub target_path: Option<String>,
    pub arguments: Option<String>,
    pub working_dir: Option<String>,
    pub icon_path: Option<PathBuf>,
}

#[derive(Debug, PartialEq, Eq)]
enum LaunchPlan {
    Execute {
        program: String,
        args: Option<String>,
        working_dir: Option<String>,
    },
    OriginatingAppUmid {
        umid: String,
        target: String,
    },
    ShellOpen {
        target: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
struct OriginatingApp {
    exe: PathBuf,
    args: Option<String>,
}

/// `(customDestinations-ms, automaticDestinations-ms)` files where Windows stores `app_id`'s Jump List.
fn destination_files(app_id: &str) -> Result<(PathBuf, PathBuf)> {
    let recent =
        WindowsApi::known_folder(FOLDERID_RoamingAppData)?.join(r"Microsoft\Windows\Recent");
    let hash = crc64_app_id(app_id);
    Ok((
        recent.join(format!(r"CustomDestinations\{hash}.customDestinations-ms")),
        recent.join(format!(
            r"AutomaticDestinations\{hash}.automaticDestinations-ms"
        )),
    ))
}

pub(super) fn extract_shell_link_entry(
    link: &IShellLinkW,
    fallback_path: Option<&str>,
) -> Option<ExtractedLink> {
    let raw_target = link_string(|buf| unsafe {
        link.GetPath(buf, &mut WIN32_FIND_DATAW::default(), SLGP_RAWPATH.0 as u32)
    });
    // links to virtual items (e.g. `This PC`) have no path, only an IDList
    let is_virtual = raw_target.is_none();
    let target_path = raw_target
        .or_else(|| idlist_name(link, SIGDN_DESKTOPABSOLUTEPARSING))
        .or_else(|| fallback_path.map(str::to_owned));
    let is_virtual = is_virtual || target_path.as_deref().is_some_and(is_shell_namespace_path);

    let title = read_link_title(link)
        .or_else(|| {
            is_virtual
                .then(|| idlist_name(link, SIGDN_NORMALDISPLAY))
                .flatten()
        })
        .or_else(|| target_path.as_deref().and_then(derive_title_from_path))?;

    let mut icon_index = 0;
    let icon_file = link_string(|buf| unsafe { link.GetIconLocation(buf, &mut icon_index) });
    let icon_path = extract_entry_icon(
        icon_file.map(|file| (PathBuf::from(file), icon_index)),
        target_path.as_deref(),
    );

    Some(ExtractedLink {
        title,
        description: link_string(|buf| unsafe { link.GetDescription(buf) }),
        arguments: link_string(|buf| unsafe { link.GetArguments(buf) }),
        working_dir: link_string(|buf| unsafe { link.GetWorkingDirectory(buf) }),
        target_path,
        icon_path,
    })
}

fn activate_file_for_app(umid: &str, target: &str) -> Result<()> {
    Com::run_with_context(|| {
        let shell_item = WindowsApi::get_shell_item(Path::new(target))?;
        let item_array: IShellItemArray =
            unsafe { SHCreateShellItemArrayFromShellItem(&shell_item)? };
        let activator: IApplicationActivationManager =
            Com::create_instance(&ApplicationActivationManager)?;
        let aumid = WindowsString::from_str(umid);
        let verb = WindowsString::from_str("open");
        unsafe {
            activator.ActivateForFile(aumid.as_pcwstr(), &item_array, verb.as_pcwstr())?;
        }
        Ok(())
    })
}

/// The app the dock item launches (resolving `.lnk` shortcuts), or the exe that owns the Jump List.
fn resolve_originating_app(
    app_path: Option<&Path>,
    app_args: Option<&str>,
    entry: &JumpListEntry,
) -> Option<OriginatingApp> {
    let explicit_args = non_empty_trimmed(app_args);
    let is_valid = |app: &OriginatingApp| is_launchable_win32_exe(&app.exe) && app.exe.is_file();

    let from_dock_item = app_path.and_then(|path| {
        if has_extension(path, "lnk") {
            let (exe, lnk_args, _) = WindowsApi::resolve_lnk_target(path).ok()?;
            let args = explicit_args
                .clone()
                .or_else(|| non_empty_trimmed(lnk_args.to_str()));
            Some(OriginatingApp { exe, args })
        } else {
            Some(OriginatingApp {
                exe: path.to_path_buf(),
                args: explicit_args.clone(),
            })
        }
    });

    from_dock_item.filter(is_valid).or_else(|| {
        Some(OriginatingApp {
            exe: PathBuf::from(entry_source_app_id(entry)),
            args: explicit_args,
        })
        .filter(is_valid)
    })
}

/// Pure launch decision: tasks/executables run as-is, documents open with the owning app.
fn plan_entry_launch(
    entry: &JumpListEntry,
    originating_app: Option<&OriginatingApp>,
    app_umid: Option<&str>,
) -> Option<LaunchPlan> {
    let target = non_empty_trimmed(entry.target_path.as_deref())?;
    let args = non_empty_trimmed(entry.arguments.as_deref());
    let working_dir = non_empty_trimmed(entry.working_dir.as_deref());

    if is_shell_namespace_path(&target) && args.is_none() {
        return Some(LaunchPlan::ShellOpen { target });
    }

    if args.is_some() || is_executable_target(&target) {
        return Some(LaunchPlan::Execute {
            program: target,
            args,
            working_dir,
        });
    }

    if let Some(app) = originating_app {
        let quoted_target = quote_path(&target);
        return Some(LaunchPlan::Execute {
            program: app.exe.to_string_lossy().into_owned(),
            args: Some(match &app.args {
                Some(app_args) => format!("{app_args} {quoted_target}"),
                None => quoted_target,
            }),
            working_dir,
        });
    }

    let source_id = entry_source_app_id(entry);
    let umid = non_empty_trimmed(app_umid)
        .or_else(|| source_id.contains('!').then(|| source_id.to_owned()));
    Some(match umid {
        Some(umid) => LaunchPlan::OriginatingAppUmid { umid, target },
        None => LaunchPlan::ShellOpen { target },
    })
}

fn entry_source_app_id(entry: &JumpListEntry) -> &str {
    match &entry.source {
        JumpListEntrySource::Automatic { app_id, .. } | JumpListEntrySource::Custom { app_id } => {
            app_id
        }
    }
}

/// Windows 11 order: Pinned, custom categories, Recent/Frequent, Tasks. An entry is only shown
/// in the first category it appears in.
fn merge_categories(
    custom: Option<custom::CustomJumpList>,
    automatic: Option<automatic::AutomaticJumpList>,
) -> Vec<JumpListCategory> {
    let (named, tasks): (Vec<_>, Vec<_>) = custom
        .map(|c| c.categories)
        .unwrap_or_default()
        .into_iter()
        .partition(|cat| cat.kind != JumpListCategoryKind::Tasks);
    let (pinned, recent) = automatic.map_or((None, None), |a| (a.pinned, a.recent));

    let mut seen = HashSet::new();
    pinned
        .into_iter()
        .chain(named)
        .chain(recent)
        .chain(tasks)
        .filter_map(|mut cat| {
            cat.items.retain(|entry| {
                seen.insert(
                    [
                        &Some(entry.title.clone()),
                        &entry.target_path,
                        &entry.arguments,
                    ]
                    .map(|v| v.as_deref().unwrap_or("").trim().to_lowercase()),
                )
            });
            (!cat.items.is_empty()).then_some(cat)
        })
        .collect()
}

fn read_link_title(link: &IShellLinkW) -> Option<String> {
    let store = link.cast::<IPropertyStore>().ok()?;
    let prop = unsafe { store.GetValue(&PKEY_Title) }.ok()?;
    resolve_link_string(&prop.to_string())
}

/// Reads a string of a shell link through `get`, which fills the given buffer.
fn link_string(get: impl FnOnce(&mut [u16]) -> windows::core::Result<()>) -> Option<String> {
    let mut buf = WindowsString::new_to_fill(1024);
    get(buf.as_mut_slice()).ok()?;
    let expanded = WindowsApi::resolve_environment_variables(&buf).unwrap_or(buf);
    resolve_link_string(&expanded.to_string())
}

/// Trims `value` and resolves `@dll,-id` resource strings; `None` when empty.
fn resolve_link_string(value: &str) -> Option<String> {
    let value = value.trim();
    if value.starts_with('@') {
        return WindowsApi::resolve_indirect_string(value)
            .ok()
            .and_then(|s| non_empty_trimmed(Some(&s)));
    }
    non_empty_trimmed(Some(value))
}

fn idlist_name(link: &IShellLinkW, sigdn: SIGDN) -> Option<String> {
    let pidl = unsafe { link.GetIDList().ok()? };
    if pidl.is_null() {
        return None;
    }
    let name = unsafe { SHGetNameFromIDList(pidl, sigdn) };
    unsafe { CoTaskMemFree(Some(pidl as *const _)) };
    let name = name.ok()?;
    let value = unsafe { name.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(name.0 as *const _)) };
    non_empty_trimmed(value.as_deref())
}

/// Icon of the link (its icon location, or the shell icon of its target), cached as a png.
fn extract_entry_icon(
    icon_location: Option<(PathBuf, i32)>,
    target: Option<&str>,
) -> Option<PathBuf> {
    let (source, index) = icon_location
        .filter(|(path, _)| path.exists())
        .map(|(path, index)| (path, Some(index)))
        .or_else(|| Some((PathBuf::from(target?), None)).filter(|(path, _)| path.exists()))?;

    let mut hasher = DefaultHasher::new();
    (source.to_string_lossy().to_lowercase(), index).hash(&mut hasher);
    let cache_dir = SEELEN_COMMON.app_temp_dir().join(ICON_CACHE_DIR);
    let cache_file = cache_dir.join(format!("{:016x}.png", hasher.finish()));
    if cache_file.is_file() {
        return Some(cache_file);
    }

    let image = match index {
        Some(index) => icon_from_module(&source, index),
        None => icon_from_file(&source),
    }
    .ok()?;
    std::fs::create_dir_all(&cache_dir).ok()?;
    image.save(&cache_file).ok()?;
    Some(cache_file)
}

fn non_empty_trimmed(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn has_extension(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn is_executable_target(target: &str) -> bool {
    let path = Path::new(target);
    ["exe", "bat", "cmd", "lnk", "msc", "com"]
        .iter()
        .any(|ext| has_extension(path, ext))
}

/// Win32 exe that can be launched directly (packaged apps under `WindowsApps` can't).
fn is_launchable_win32_exe(path: &Path) -> bool {
    has_extension(path, "exe")
        && !path
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case("WindowsApps"))
}

fn is_shell_namespace_path(target: &str) -> bool {
    target.trim().starts_with("::")
}

/// Quotes a path as a command line argument (paths can't contain `"`, but a trailing `\` would
/// escape the closing quote).
fn quote_path(path: &str) -> String {
    let escape = if path.ends_with('\\') { "\\" } else { "" };
    format!("\"{path}{escape}\"")
}

fn derive_title_from_path(raw: &str) -> Option<String> {
    let path = Path::new(raw);
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    non_empty_trimmed(Some(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_entry(id: &str, title: &str, target: &str) -> JumpListEntry {
        JumpListEntry {
            id: id.to_owned(),
            title: title.to_owned(),
            description: None,
            target_path: Some(target.to_owned()),
            arguments: None,
            working_dir: None,
            icon_path: None,
            source: JumpListEntrySource::Custom {
                app_id: "test".to_owned(),
            },
        }
    }

    #[test]
    fn merge_orders_categories_and_deduplicates_entries() {
        let custom = custom::CustomJumpList {
            categories: vec![
                JumpListCategory {
                    kind: JumpListCategoryKind::Tasks,
                    title: None,
                    items: vec![make_entry("t1", "New Window", "app.exe")],
                },
                JumpListCategory {
                    kind: JumpListCategoryKind::Custom,
                    title: Some("Workspaces".to_owned()),
                    items: vec![
                        make_entry("c1", "Spec", r"C:\Work\Spec.docx"),
                        make_entry("c2", "Plan", r"C:\Work\Plan.docx"),
                    ],
                },
            ],
            known_category: Some(JumpListCategoryKind::Frequent),
        };

        let automatic = automatic::AutomaticJumpList {
            pinned: Some(JumpListCategory {
                kind: JumpListCategoryKind::Pinned,
                title: None,
                items: vec![make_entry("p1", "Spec", r"c:\work\spec.docx")],
            }),
            recent: Some(JumpListCategory {
                kind: JumpListCategoryKind::Frequent,
                title: None,
                items: vec![
                    make_entry("r1", "Plan", r"C:\Work\Plan.docx"),
                    make_entry("r2", "Notes", r"C:\Work\Notes.txt"),
                ],
            }),
        };

        let merged = merge_categories(Some(custom), Some(automatic));
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].kind, JumpListCategoryKind::Pinned);
        assert_eq!(merged[0].items.len(), 1);
        assert_eq!(merged[1].kind, JumpListCategoryKind::Custom);
        assert_eq!(merged[1].items.len(), 1);
        assert_eq!(merged[1].items[0].title, "Plan");
        assert_eq!(merged[2].kind, JumpListCategoryKind::Frequent);
        assert_eq!(merged[2].items.len(), 1);
        assert_eq!(merged[2].items[0].title, "Notes");
        assert_eq!(merged[3].kind, JumpListCategoryKind::Tasks);
    }

    #[test]
    fn detects_shell_namespace_paths() {
        assert!(is_shell_namespace_path(
            "::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}"
        ));
        assert!(is_shell_namespace_path(
            "  ::{20D04FE0-3AEA-1069-A2D8-08002B30309D}  "
        ));
        assert!(!is_shell_namespace_path(r"C:\Users\me\Desktop"));
        assert!(!is_shell_namespace_path(
            r"shell:AppsFolder\Microsoft.Windows.Explorer"
        ));
        assert!(!is_shell_namespace_path("https://example.com"));
        assert!(!is_shell_namespace_path(""));
    }

    #[test]
    fn derives_titles_from_paths() {
        assert_eq!(
            derive_title_from_path(r"C:\Work\Spec.docx"),
            Some("Spec.docx".to_owned())
        );
        assert_eq!(derive_title_from_path(r"C:\"), Some(r"C:\".to_owned()));
        assert_eq!(derive_title_from_path("   "), None);
    }

    #[test]
    fn plans_document_launch_with_originating_app_and_keeps_direct_tasks() {
        let mut doc = make_entry("d1", "notes.txt", r"C:\My Work\notes.txt");
        doc.working_dir = Some(r"C:\My Work".to_owned());
        let editor = OriginatingApp {
            exe: PathBuf::from(r"C:\Program Files\Notepad++\notepad++.exe"),
            args: None,
        };

        assert_eq!(
            plan_entry_launch(&doc, Some(&editor), None),
            Some(LaunchPlan::Execute {
                program: r"C:\Program Files\Notepad++\notepad++.exe".to_owned(),
                args: Some(r#""C:\My Work\notes.txt""#.to_owned()),
                working_dir: Some(r"C:\My Work".to_owned()),
            })
        );

        let chrome_profile = OriginatingApp {
            exe: PathBuf::from(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            args: Some(r#"--profile-directory="Profile 2""#.to_owned()),
        };
        assert_eq!(
            plan_entry_launch(&doc, Some(&chrome_profile), None),
            Some(LaunchPlan::Execute {
                program: r"C:\Program Files\Google\Chrome\Application\chrome.exe".to_owned(),
                args: Some(r#"--profile-directory="Profile 2" "C:\My Work\notes.txt""#.to_owned()),
                working_dir: Some(r"C:\My Work".to_owned()),
            })
        );

        let mut task = make_entry("t1", "New Window", r"C:\Apps\Code.exe");
        task.arguments = Some("--new-window".to_owned());
        assert_eq!(
            plan_entry_launch(&task, Some(&editor), None),
            Some(LaunchPlan::Execute {
                program: r"C:\Apps\Code.exe".to_owned(),
                args: Some("--new-window".to_owned()),
                working_dir: None,
            })
        );

        assert_eq!(
            plan_entry_launch(
                &doc,
                None,
                Some("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App")
            ),
            Some(LaunchPlan::OriginatingAppUmid {
                umid: "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App".to_owned(),
                target: r"C:\My Work\notes.txt".to_owned(),
            })
        );

        assert_eq!(
            plan_entry_launch(&doc, None, None),
            Some(LaunchPlan::ShellOpen {
                target: r"C:\My Work\notes.txt".to_owned(),
            })
        );

        let explorer = OriginatingApp {
            exe: PathBuf::from(r"C:\Windows\explorer.exe"),
            args: None,
        };
        let ns = make_entry("ns1", "Home", "::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}");
        assert_eq!(
            plan_entry_launch(&ns, Some(&explorer), None),
            Some(LaunchPlan::ShellOpen {
                target: "::{f874310e-b6b7-47dc-bc84-b9e6b38f5903}".to_owned(),
            })
        );

        let empty = make_entry("e1", "Empty", "  ");
        assert_eq!(plan_entry_launch(&empty, Some(&editor), None), None);
    }

    #[test]
    fn quotes_paths_as_arguments() {
        assert_eq!(quote_path(r"C:\Work\notes.txt"), r#""C:\Work\notes.txt""#);
        assert_eq!(quote_path(r"C:\"), r#""C:\\""#);
    }

    #[test]
    fn recognizes_launchable_win32_exes_and_excludes_windows_apps() {
        assert!(is_launchable_win32_exe(Path::new(
            r"C:\Program Files\Notepad++\notepad++.exe"
        )));
        assert!(!is_launchable_win32_exe(Path::new(
            r"C:\Program Files\WindowsApps\App\app.exe"
        )));
        assert!(!is_launchable_win32_exe(Path::new(
            r"C:\Users\me\Desktop\App.lnk"
        )));
    }
}
