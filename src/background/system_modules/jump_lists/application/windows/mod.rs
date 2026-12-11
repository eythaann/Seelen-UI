mod app_id;
mod automatic;
mod custom;
mod pinning;

use std::{
    collections::HashSet,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::Duration,
};

use notify_debouncer_full::{
    DebounceEventResult, Debouncer, FileIdMap, new_debouncer,
    notify::{ReadDirectoryChangesWatcher, RecursiveMode},
};

use seelen_core::system_state::{
    AppJumpList, JumpListCategory, JumpListCategoryKind, JumpListEntry, JumpListEntrySource,
};
use slu_utils::windows::{Com, WindowsString};
use windows::{
    Win32::{
        Storage::{EnhancedStorage::PKEY_Title, FileSystem::WIN32_FIND_DATAW},
        System::Com::CoTaskMemFree,
        UI::Controls::INFOTIPSIZE,
        UI::Shell::{
            ApplicationActivationManager, Common::IObjectArray, DestinationList,
            FOLDERID_RoamingAppData, IApplicationActivationManager, ICustomDestinationList,
            IShellItem, IShellItemArray, IShellLinkW, PropertiesSystem::IPropertyStore,
            SHCreateShellItemArrayFromShellItem, SHGetNameFromIDList, SIGDN,
            SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY, SLGP_RAWPATH,
        },
    },
    core::{IUnknown, Interface},
};

use crate::{
    error::Result,
    platform::shell,
    resources::icon_extractor::{icon_from_file, icon_from_module},
    system_modules::jump_lists::domain::{JumpListApp, JumpListsEvent, JumpListsSystem},
    utils::constants::SEELEN_COMMON,
    windows_api::WindowsApi,
};

use self::{
    app_id::{candidate_app_ids, crc64_app_id},
    automatic::{read_automatic_destinations, remove_automatic_entry, set_automatic_entry_pinned},
    custom::{pin_custom_entry, read_custom_destinations},
};

const ICON_CACHE_DIR: &str = "jump-list-icons";
const WATCHER_DEBOUNCE: Duration = Duration::from_secs(1);
/// Used when the shell can't be asked for its Jump List slots.
const DEFAULT_SLOTS: u32 = 10;

pub struct WindowsJumpLists {
    /// Watches the Jump List folders, dropping it stops the watching.
    watcher: Option<Debouncer<ReadDirectoryChangesWatcher, FileIdMap>>,
}

impl JumpListsSystem for WindowsJumpLists {
    fn create() -> Self {
        Self { watcher: None }
    }

    fn init<F>(&mut self, on_event: F) -> Result<()>
    where
        F: Fn(JumpListsEvent) + Send + Sync + 'static,
    {
        let mut watcher = new_debouncer(
            WATCHER_DEBOUNCE,
            None,
            move |result: DebounceEventResult| match result {
                Ok(_) => on_event(JumpListsEvent::Changed),
                Err(errors) => log::error!("Jump List watcher error: {errors:?}"),
            },
        )?;
        let recent = recent_folder()?;
        // Windows creates these lazily, so they may not exist yet
        for folder in ["AutomaticDestinations", "CustomDestinations"] {
            let path = recent.join(folder);
            std::fs::create_dir_all(&path)?;
            if let Err(err) = watcher.watch(&path, RecursiveMode::NonRecursive) {
                log::error!("Failed to watch {path:?}: {err:?}");
            }
        }
        self.watcher = Some(watcher);
        Ok(())
    }

    fn get_jump_list(&self, app: &JumpListApp) -> Result<AppJumpList> {
        let slots = shell_slots();
        for app_id in candidate_app_ids(app.program(), app.umid.as_deref()) {
            let (custom_path, auto_path) = destination_files(&app_id)?;
            let custom = read_custom_destinations(&app_id, &custom_path).ok();
            let known_kind = known_category_kind(custom.as_ref());
            let automatic =
                read_automatic_destinations(&app_id, &auto_path, known_kind, slots).ok();

            let categories = apply_slot_budget(merge_categories(custom, automatic), slots as usize);
            if !categories.is_empty() {
                return Ok(AppJumpList { categories });
            }
        }
        Ok(AppJumpList::default())
    }

    fn launch_entry(&self, entry: &JumpListEntry, app: &JumpListApp) -> Result<()> {
        let app_args = app.args();
        let originating_app = resolve_originating_app(app.program(), app_args.as_deref(), entry);
        match plan_entry_launch(entry, originating_app.as_ref(), app.umid.as_deref())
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
        let JumpListEntrySource::Automatic { app_id } = &entry.source else {
            return Err("Only automatic Jump List entries can be removed".into());
        };
        let (_, auto_path) = destination_files(app_id)?;
        remove_automatic_entry(app_id, &auto_path, entry)
    }

    fn set_entry_pinned(&self, entry: &JumpListEntry, pinned: bool) -> Result<()> {
        match &entry.source {
            JumpListEntrySource::Automatic { app_id } => {
                let (_, auto_path) = destination_files(app_id)?;
                set_automatic_entry_pinned(app_id, &auto_path, entry, pinned)
            }
            // once pinned, the entry is read back as an automatic one, so it's only unpinned there
            JumpListEntrySource::Custom { app_id } if pinned => {
                let (custom_path, _) = destination_files(app_id)?;
                pin_custom_entry(app_id, &custom_path, entry)
            }
            JumpListEntrySource::Custom { .. } => {
                Err("Custom Jump List entries can't be unpinned".into())
            }
        }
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

fn recent_folder() -> Result<PathBuf> {
    Ok(WindowsApi::known_folder(FOLDERID_RoamingAppData)?.join(r"Microsoft\Windows\Recent"))
}

/// `(customDestinations-ms, automaticDestinations-ms)` files where Windows stores `app_id`'s Jump List.
fn destination_files(app_id: &str) -> Result<(PathBuf, PathBuf)> {
    let recent = recent_folder()?;
    let hash = crc64_app_id(app_id);
    Ok((
        recent.join(format!(r"CustomDestinations\{hash}.customDestinations-ms")),
        recent.join(format!(
            r"AutomaticDestinations\{hash}.automaticDestinations-ms"
        )),
    ))
}

/// Destinations the shell shows in a Jump List, from `ICustomDestinationList::BeginList`. The list
/// is aborted, so nothing is written.
fn shell_slots() -> u32 {
    let slots = Com::run_with_context(|| -> Result<u32> {
        let list: ICustomDestinationList = Com::create_instance(&DestinationList)?;
        let mut slots = 0u32;
        let _removed: IObjectArray = unsafe { list.BeginList(&mut slots)? };
        unsafe { list.AbortList()? };
        Ok(slots)
    });
    match slots {
        Ok(slots) if slots > 0 => slots,
        other => {
            log::debug!("Using default Jump List slots, BeginList gave {other:?}");
            DEFAULT_SLOTS
        }
    }
}

/// The automatic category the shell shows: Recent for apps without a custom list, otherwise only
/// the one the app declared through `AppendKnownCategory` (none if it didn't).
fn known_category_kind(custom: Option<&custom::CustomJumpList>) -> Option<JumpListCategoryKind> {
    match custom {
        Some(custom) => custom.known_category,
        None => Some(JumpListCategoryKind::Recent),
    }
}

/// Fits the destinations into the shell's `slots`. Pinned entries (chosen by the user) and tasks
/// (not destinations) are always shown and don't count; the slots are shared fairly by the other
/// categories, so a long one can't hide the next ones.
fn apply_slot_budget(mut categories: Vec<JumpListCategory>, slots: usize) -> Vec<JumpListCategory> {
    let is_limited = |cat: &JumpListCategory| {
        !matches!(
            cat.kind,
            JumpListCategoryKind::Pinned | JumpListCategoryKind::Tasks
        )
    };
    let sizes: Vec<_> = categories
        .iter()
        .filter(|cat| is_limited(cat))
        .map(|cat| cat.items.len())
        .collect();
    let mut shares = fair_shares(&sizes, slots).into_iter();

    for cat in categories.iter_mut().filter(|cat| is_limited(cat)) {
        cat.items.truncate(shares.next().unwrap_or(0));
    }
    categories.retain(|cat| !cat.items.is_empty());
    categories
}

/// Splits `slots` between sections of `sizes` items, one at a time in turns. Every non-empty
/// section gets at least one item, even past `slots`.
fn fair_shares(sizes: &[usize], slots: usize) -> Vec<usize> {
    let mut shares: Vec<usize> = sizes.iter().map(|&size| size.min(1)).collect();
    let mut remaining = slots.saturating_sub(shares.iter().sum());
    while remaining > 0 {
        let mut progressed = false;
        for (share, &size) in shares.iter_mut().zip(sizes) {
            if remaining > 0 && *share < size {
                *share += 1;
                remaining -= 1;
                progressed = true;
            }
        }
        if !progressed {
            break;
        }
    }
    shares
}

/// A destination returned by the shell, either an `IShellLinkW` or an `IShellItem`.
pub(super) fn extract_destination(object: &IUnknown) -> Option<ExtractedLink> {
    if let Ok(link) = object.cast::<IShellLinkW>() {
        return extract_shell_link_entry(&link, None);
    }
    let item = object.cast::<IShellItem>().ok()?;
    let target_path = shell_item_name(&item, SIGDN_DESKTOPABSOLUTEPARSING);
    let title = shell_item_name(&item, SIGDN_NORMALDISPLAY)
        .or_else(|| target_path.as_deref().and_then(derive_title_from_path))?;
    Some(ExtractedLink {
        title,
        description: None,
        icon_path: extract_entry_icon(None, target_path.as_deref()),
        target_path,
        arguments: None,
        working_dir: None,
    })
}

/// Whether `extracted` is the destination `entry` was read from (same target and arguments).
pub(super) fn is_same_destination(extracted: &ExtractedLink, entry: &JumpListEntry) -> bool {
    destination_key(&extracted.target_path, &extracted.arguments)
        == destination_key(&entry.target_path, &entry.arguments)
}

/// Identifies a destination, which has no stable id: its target and arguments, normalized.
pub(super) fn destination_key(target: &Option<String>, arguments: &Option<String>) -> [String; 2] {
    [target, arguments].map(|v| v.as_deref().unwrap_or("").trim().to_lowercase())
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
    let app_args = non_empty_trimmed(app_args);
    let is_valid = |app: &OriginatingApp| is_launchable_win32_exe(&app.exe) && app.exe.is_file();

    let from_dock_item = app_path.and_then(|path| {
        if !has_extension(path, "lnk") {
            return Some(OriginatingApp {
                exe: path.to_path_buf(),
                args: app_args.clone(),
            });
        }
        let (exe, lnk_args, _) = WindowsApi::resolve_lnk_target(path).ok()?;
        Some(OriginatingApp {
            exe,
            args: app_args
                .clone()
                .or_else(|| non_empty_trimmed(lnk_args.to_str())),
        })
    });
    let from_source = OriginatingApp {
        exe: PathBuf::from(entry_source_app_id(entry)),
        args: app_args,
    };
    from_dock_item
        .filter(is_valid)
        .or_else(|| Some(from_source).filter(is_valid))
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
    let (pinned, known) = automatic.map_or((None, None), |a| (a.pinned, a.known));

    let mut seen = HashSet::new();
    pinned
        .into_iter()
        .chain(named)
        .chain(known)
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

/// Reads a string of a shell link through `get`, which fills the given buffer (sized for the
/// longest field, description and arguments are capped at `INFOTIPSIZE`).
fn link_string(get: impl FnOnce(&mut [u16]) -> windows::core::Result<()>) -> Option<String> {
    let mut buf = WindowsString::new_to_fill(INFOTIPSIZE as usize);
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

fn shell_item_name(item: &IShellItem, sigdn: SIGDN) -> Option<String> {
    let name = unsafe { item.GetDisplayName(sigdn) }.ok()?;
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
            known: Some(JumpListCategory {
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

    fn make_category(kind: JumpListCategoryKind, count: usize) -> JumpListCategory {
        JumpListCategory {
            kind,
            title: None,
            items: (0..count)
                .map(|i| make_entry(&format!("{kind:?}{i}"), "item", &format!(r"C:\{i}.txt")))
                .collect(),
        }
    }

    fn sizes(categories: &[JumpListCategory]) -> Vec<(JumpListCategoryKind, usize)> {
        categories.iter().map(|c| (c.kind, c.items.len())).collect()
    }

    #[test]
    fn slot_budget_is_shared_fairly_and_skips_pinned_and_tasks() {
        use JumpListCategoryKind::*;

        // VSCode: the custom category can't hide Recent
        let categories = vec![
            make_category(Pinned, 2),
            make_category(Custom, 8),
            make_category(Recent, 10),
            make_category(Tasks, 1),
        ];
        assert_eq!(
            sizes(&apply_slot_budget(categories, 10)),
            [(Pinned, 2), (Custom, 5), (Recent, 5), (Tasks, 1)]
        );

        // Explorer: pinned don't use the slots
        let categories = vec![make_category(Pinned, 9), make_category(Frequent, 20)];
        assert_eq!(
            sizes(&apply_slot_budget(categories, 10)),
            [(Pinned, 9), (Frequent, 10)]
        );
    }

    #[test]
    fn fair_shares_give_unused_slots_to_others_and_one_to_each_section() {
        // a short section leaves its unused slots to the others
        assert_eq!(fair_shares(&[2, 20, 20], 10), [2, 4, 4]);
        // every non-empty section shows something, even past the slots
        assert_eq!(fair_shares(&[5, 5, 5], 2), [1, 1, 1]);
        // empty sections get nothing and fewer items than slots are all shown
        assert_eq!(fair_shares(&[0, 3], 10), [0, 3]);
    }

    #[test]
    fn known_category_follows_the_custom_list() {
        let custom = |known_category| custom::CustomJumpList {
            categories: Vec::new(),
            known_category,
        };
        assert_eq!(
            known_category_kind(None),
            Some(JumpListCategoryKind::Recent)
        );
        assert_eq!(known_category_kind(Some(&custom(None))), None);
        assert_eq!(
            known_category_kind(Some(&custom(Some(JumpListCategoryKind::Frequent)))),
            Some(JumpListCategoryKind::Frequent)
        );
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
