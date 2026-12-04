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
        Foundation::{MAX_PATH, PROPERTYKEY},
        Storage::{
            EnhancedStorage::PKEY_Title,
            FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, WIN32_FIND_DATAW},
        },
        System::Com::{CoTaskMemFree, IStream, STATFLAG_NONAME, STATSTG},
        UI::{
            Shell::{
                Common::ITEMIDLIST, ExtractIconExW, FOLDERID_RoamingAppData, IShellLinkW,
                PropertiesSystem::IPropertyStore, SEE_MASK_IDLIST, SHELLEXECUTEINFOW, SHFILEINFOW,
                SHGFI_ICON, SHGFI_LARGEICON, SHGetFileInfoW, SHGetNameFromIDList,
                SIGDN_DESKTOPABSOLUTEPARSING, SIGDN_NORMALDISPLAY, SLGP_RAWPATH, ShellExecuteExW,
            },
            WindowsAndMessaging::{HICON, SW_SHOWNORMAL},
        },
    },
    core::{Interface, PWSTR},
};
use windows_core::Owned;

use crate::{
    error::Result,
    platform::shell,
    resources::icon_extractor::crop_transparent_borders,
    system_modules::jump_lists::domain::JumpListsSystem,
    utils::constants::SEELEN_COMMON,
    windows_api::{WindowsApi, icon::convert_hicon_to_rgba_image},
};

use self::{
    app_id::{candidate_app_ids, crc64_app_id},
    automatic::{
        auto_file_path, load_automatic_shell_link, read_automatic_destinations,
        remove_automatic_entry,
    },
    custom::{load_custom_shell_link, read_custom_destinations},
};

const MAX_DEST_STREAM_BYTES: usize = 16 * 1024 * 1024;
const ICON_CACHE_DIR: &str = "jump-list-icons";

pub struct WindowsJumpLists;

impl JumpListsSystem for WindowsJumpLists {
    fn create() -> Self {
        Self
    }

    fn get_jump_list(&self, path: Option<&Path>, umid: Option<&str>) -> Result<AppJumpList> {
        let Ok(roaming) = WindowsApi::known_folder(FOLDERID_RoamingAppData) else {
            return Ok(AppJumpList::default());
        };
        let recent_dir = roaming.join("Microsoft").join("Windows").join("Recent");
        let candidates = candidate_app_ids(path, umid);

        for app_id in candidates {
            let hash = crc64_app_id(&app_id);
            let custom_path = custom_file_path(&recent_dir, &hash);
            let auto_path = auto_file_path(&recent_dir, &hash);

            if !custom_path.is_file() && !auto_path.is_file() {
                continue;
            }

            let custom = if custom_path.is_file() {
                read_custom_destinations(&app_id, &custom_path).ok()
            } else {
                None
            };
            let automatic = read_automatic_destinations(&app_id, &auto_path).ok();

            let categories = merge_categories(custom, automatic);
            if !categories.is_empty() {
                return Ok(AppJumpList {
                    app_id: Some(app_id),
                    categories,
                });
            }
        }

        Ok(AppJumpList::default())
    }

    fn launch_entry(&self, entry: &JumpListEntry) -> Result<()> {
        if let Some(target) = entry
            .target_path
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            let has_args = entry
                .arguments
                .as_deref()
                .is_some_and(|a| !a.trim().is_empty());
            let working_dir = entry
                .working_dir
                .as_deref()
                .filter(|w| !w.trim().is_empty())
                .map(Path::new);
            if is_shell_namespace_path(target) && !has_args && working_dir.is_none() {
                if launch_entry_id_list(entry).is_ok() {
                    return Ok(());
                }
                return shell::open(target);
            }
            let is_executable = Path::new(target).extension().is_some_and(|ext| {
                matches!(
                    ext.to_string_lossy().to_lowercase().as_str(),
                    "exe" | "bat" | "cmd" | "lnk" | "msc" | "com"
                )
            });
            if has_args || is_executable || working_dir.is_some() {
                return shell::execute(target, entry.arguments.as_deref(), working_dir, false);
            }
            return shell::open(target);
        }

        launch_entry_id_list(entry)
    }

    fn remove_entry(&self, entry: &JumpListEntry) -> Result<bool> {
        let JumpListEntrySource::Automatic {
            app_id,
            stream_name,
            entry_path,
        } = &entry.source
        else {
            return Ok(false);
        };

        let roaming = WindowsApi::known_folder(FOLDERID_RoamingAppData)?;
        let recent_dir = roaming.join("Microsoft").join("Windows").join("Recent");
        let hash = crc64_app_id(app_id);
        let auto_file = auto_file_path(&recent_dir, &hash);

        remove_automatic_entry(&auto_file, app_id, stream_name.as_deref(), entry_path)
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

pub(super) fn read_stream_bytes(stream: &IStream) -> Result<Vec<u8>> {
    let mut stat = STATSTG::default();
    unsafe { stream.Stat(&mut stat, STATFLAG_NONAME)? };
    let size = usize::try_from(stat.cbSize)
        .unwrap_or(0)
        .min(MAX_DEST_STREAM_BYTES);
    let mut buf = vec![0u8; size];
    let mut offset = 0usize;
    while offset < size {
        let mut read = 0u32;
        let chunk = (size - offset) as u32;
        unsafe {
            stream
                .Read(buf[offset..].as_mut_ptr() as *mut _, chunk, Some(&mut read))
                .ok()?;
        }
        if read == 0 {
            break;
        }
        offset += read as usize;
    }
    buf.truncate(offset);
    Ok(buf)
}

pub(super) fn extract_shell_link_entry(
    link: &IShellLinkW,
    fallback_path: Option<&str>,
) -> Option<ExtractedLink> {
    let raw_target = shell_link_path(link);
    let has_raw_target = raw_target.is_some();
    let pidl_target = if !has_raw_target {
        shell_link_idlist_name(link, SIGDN_DESKTOPABSOLUTEPARSING)
    } else {
        None
    };
    let target_path = raw_target
        .or(pidl_target)
        .or_else(|| fallback_path.map(str::to_owned));

    let title = read_link_title(link)
        .or_else(|| {
            (!has_raw_target || target_path.as_deref().is_some_and(is_shell_namespace_path))
                .then(|| shell_link_idlist_name(link, SIGDN_NORMALDISPLAY))
                .flatten()
        })
        .or_else(|| target_path.as_deref().and_then(derive_title_from_path))?;

    let description = shell_link_description(link);
    let arguments = shell_link_arguments(link);
    let working_dir = shell_link_working_dir(link);
    let icon_loc = shell_link_icon_location(link);

    let icon_path = extract_entry_icon(icon_loc.as_ref(), target_path.as_deref());

    Some(ExtractedLink {
        title,
        description,
        target_path,
        arguments,
        working_dir,
        icon_path,
    })
}

fn launch_entry_id_list(entry: &JumpListEntry) -> Result<()> {
    let roaming = WindowsApi::known_folder(FOLDERID_RoamingAppData)?;
    let recent_dir = roaming.join("Microsoft").join("Windows").join("Recent");

    Com::run_with_context(|| {
        let link = match &entry.source {
            JumpListEntrySource::Automatic {
                app_id,
                stream_name: Some(stream),
                ..
            } => {
                let hash = crc64_app_id(app_id);
                load_automatic_shell_link(&auto_file_path(&recent_dir, &hash), stream)?
            }
            JumpListEntrySource::Custom {
                app_id,
                category_index,
                item_index,
            } => {
                let hash = crc64_app_id(app_id);
                load_custom_shell_link(
                    &custom_file_path(&recent_dir, &hash),
                    *category_index,
                    *item_index,
                )?
            }
            _ => return Err("Jump List entry has no target path or stream".into()),
        };

        let pidl = unsafe { link.GetIDList()? };
        if pidl.is_null() {
            return Err("Jump List entry has no shell item IDList".into());
        }
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_IDLIST,
            lpIDList: pidl as *mut _,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        let res = unsafe { ShellExecuteExW(&mut info) };
        unsafe { CoTaskMemFree(Some(pidl as *const _)) };
        res.map_err(Into::into)
    })
}

fn custom_file_path(recent_dir: &Path, hash: &str) -> PathBuf {
    recent_dir
        .join("CustomDestinations")
        .join(format!("{hash}.customDestinations-ms"))
}

fn merge_categories(
    custom: Option<custom::CustomJumpList>,
    automatic: Option<automatic::AutomaticJumpList>,
) -> Vec<JumpListCategory> {
    let mut out: Vec<JumpListCategory> = Vec::new();
    let mut seen: HashSet<(String, String, String)> = HashSet::new();

    let (custom_cats, known_prefs) = match custom {
        Some(c) => (c.categories, c.known_categories),
        None => (Vec::new(), Vec::new()),
    };

    let (auto_pinned, auto_recent) = match automatic {
        Some(a) => (a.pinned, a.recent),
        None => (None, None),
    };

    // Split Custom named categories from Tasks so Tasks come last (Windows 11 order).
    let mut named_custom = Vec::new();
    let mut tasks = Vec::new();
    for cat in custom_cats {
        if cat.kind == JumpListCategoryKind::Tasks {
            tasks.push(cat);
        } else {
            named_custom.push(cat);
        }
    }

    if let Some(pinned) = auto_pinned {
        push_dedup_category(&mut out, pinned, &mut seen);
    }

    for cat in named_custom {
        push_dedup_category(&mut out, cat, &mut seen);
    }

    if let Some(mut recent) = auto_recent {
        if let Some(&pref) = known_prefs.first() {
            recent.kind = pref;
        }
        push_dedup_category(&mut out, recent, &mut seen);
    }

    for cat in tasks {
        push_dedup_category(&mut out, cat, &mut seen);
    }

    out
}

fn push_dedup_category(
    out: &mut Vec<JumpListCategory>,
    mut cat: JumpListCategory,
    seen: &mut HashSet<(String, String, String)>,
) {
    cat.items.retain(|entry| {
        let key = (
            entry.title.trim().to_lowercase(),
            entry
                .target_path
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_lowercase(),
            entry
                .arguments
                .as_deref()
                .unwrap_or("")
                .trim()
                .to_lowercase(),
        );
        seen.insert(key)
    });
    if !cat.items.is_empty() {
        out.push(cat);
    }
}

fn read_link_title(link: &IShellLinkW) -> Option<String> {
    let store = link.cast::<IPropertyStore>().ok()?;
    let key: PROPERTYKEY = PKEY_Title;
    let prop = unsafe { store.GetValue(&key) }.ok()?;
    if prop.is_empty() {
        return None;
    }
    let raw = prop.to_string();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let resolved = if trimmed.starts_with('@') {
        WindowsApi::resolve_indirect_string(trimmed).unwrap_or_else(|_| trimmed.to_owned())
    } else {
        trimmed.to_owned()
    };
    (!resolved.trim().is_empty()).then_some(resolved)
}

fn shell_link_path(link: &IShellLinkW) -> Option<String> {
    let mut buf = WindowsString::new_to_fill(1024);
    let mut find = WIN32_FIND_DATAW::default();
    if unsafe { link.GetPath(buf.as_mut_slice(), &mut find, SLGP_RAWPATH.0 as u32) }.is_err() {
        return None;
    }
    let resolved = WindowsApi::resolve_environment_variables(&buf)
        .unwrap_or(buf)
        .to_string();
    let trimmed = resolved.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn shell_link_idlist_name(
    link: &IShellLinkW,
    sigdn: windows::Win32::UI::Shell::SIGDN,
) -> Option<String> {
    let pidl: *mut ITEMIDLIST = unsafe { link.GetIDList().ok()? };
    if pidl.is_null() {
        return None;
    }
    let name: Option<PWSTR> = unsafe { SHGetNameFromIDList(pidl, sigdn).ok() };
    unsafe { CoTaskMemFree(Some(pidl as *const _)) };
    let pwstr = name?;
    let s = unsafe { pwstr.to_string() }.ok();
    unsafe { CoTaskMemFree(Some(pwstr.0 as *const _)) };
    s.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

fn shell_link_description(link: &IShellLinkW) -> Option<String> {
    let mut buf = WindowsString::new_to_fill(1024);
    unsafe { link.GetDescription(buf.as_mut_slice()).ok()? };
    let s = buf.to_string();
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('@') {
        WindowsApi::resolve_indirect_string(trimmed).ok()
    } else {
        Some(trimmed.to_owned())
    }
}

fn shell_link_arguments(link: &IShellLinkW) -> Option<String> {
    let mut buf = WindowsString::new_to_fill(1024);
    unsafe { link.GetArguments(buf.as_mut_slice()).ok()? };
    let s = buf.to_string();
    (!s.trim().is_empty()).then(|| s.trim().to_owned())
}

fn shell_link_working_dir(link: &IShellLinkW) -> Option<String> {
    let mut buf = WindowsString::new_to_fill(1024);
    unsafe { link.GetWorkingDirectory(buf.as_mut_slice()).ok()? };
    let resolved = WindowsApi::resolve_environment_variables(&buf)
        .unwrap_or(buf)
        .to_string();
    (!resolved.trim().is_empty()).then(|| resolved.trim().to_owned())
}

fn shell_link_icon_location(link: &IShellLinkW) -> Option<(PathBuf, i32)> {
    let mut buf = WindowsString::new_to_fill(MAX_PATH as usize * 2);
    let mut index = 0i32;
    unsafe { link.GetIconLocation(buf.as_mut_slice(), &mut index).ok()? };
    let resolved = WindowsApi::resolve_environment_variables(&buf)
        .unwrap_or(buf)
        .to_string();
    let trimmed = resolved.trim();
    (!trimmed.is_empty()).then(|| (PathBuf::from(trimmed), index))
}

fn is_shell_namespace_path(target: &str) -> bool {
    target.trim().starts_with("::")
}

fn derive_title_from_path(raw: &str) -> Option<String> {
    let path = Path::new(raw);
    path.file_name()
        .or(Some(path.as_os_str()))
        .map(|s| s.to_string_lossy().to_string())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| (!raw.trim().is_empty()).then(|| raw.trim().to_owned()))
}

fn extract_entry_icon(
    icon_loc: Option<&(PathBuf, i32)>,
    target_path: Option<&str>,
) -> Option<PathBuf> {
    let (cache_key, cache_index) = if let Some((path, idx)) = icon_loc {
        (path.to_string_lossy().to_lowercase(), *idx)
    } else {
        let target = target_path?;
        let p = Path::new(target);
        if !p.exists() {
            return None;
        }
        (target.to_lowercase(), i32::MIN)
    };

    let mut hasher = DefaultHasher::new();
    cache_key.hash(&mut hasher);
    cache_index.hash(&mut hasher);
    let cache_dir = SEELEN_COMMON.app_temp_dir().join(ICON_CACHE_DIR);
    let cache_file = cache_dir.join(format!("{:016x}.png", hasher.finish()));
    if cache_file.is_file() {
        return Some(cache_file);
    }

    let hicon = if let Some((icon_path, index)) = icon_loc {
        if !icon_path.exists() {
            target_path.and_then(file_shell_hicon)
        } else {
            module_hicon(icon_path, *index).or_else(|| target_path.and_then(file_shell_hicon))
        }
    } else {
        target_path.and_then(file_shell_hicon)
    }?;

    let rgba = convert_hicon_to_rgba_image(&hicon).ok()?;
    let cropped = crop_transparent_borders(&rgba);
    if std::fs::create_dir_all(&cache_dir).is_err() {
        return None;
    }
    cropped.save(&cache_file).ok()?;
    Some(cache_file)
}

fn module_hicon(path: &Path, index: i32) -> Option<Owned<HICON>> {
    let wpath = WindowsString::from_os_string(path.as_os_str());
    let mut hicon = HICON::default();
    let count = unsafe { ExtractIconExW(wpath.as_pcwstr(), index, Some(&mut hicon), None, 1) };
    if count == 0 || hicon.is_invalid() {
        return None;
    }
    Some(unsafe { Owned::new(hicon) })
}

fn file_shell_hicon(target: &str) -> Option<Owned<HICON>> {
    let path = Path::new(target);
    if !path.exists() {
        return None;
    }
    let wpath = WindowsString::from_os_string(path.as_os_str());
    let mut info = SHFILEINFOW::default();
    let res = unsafe {
        SHGetFileInfoW(
            wpath.as_pcwstr(),
            FILE_FLAGS_AND_ATTRIBUTES(0),
            Some(&mut info),
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if res == 0 || info.hIcon.is_invalid() {
        return None;
    }
    Some(unsafe { Owned::new(info.hIcon) })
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
            removable: false,
            source: JumpListEntrySource::Custom {
                app_id: "test".to_owned(),
                category_index: 0,
                item_index: 0,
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
            known_categories: vec![JumpListCategoryKind::Frequent],
        };

        let automatic = automatic::AutomaticJumpList {
            pinned: Some(JumpListCategory {
                kind: JumpListCategoryKind::Pinned,
                title: None,
                items: vec![make_entry("p1", "Spec", r"c:\work\spec.docx")],
            }),
            recent: Some(JumpListCategory {
                kind: JumpListCategoryKind::Recent,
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
}
