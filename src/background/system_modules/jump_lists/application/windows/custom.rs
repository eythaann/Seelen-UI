//! Reads Windows `.customDestinations-ms` Jump Lists (Custom, Known, and Tasks categories).

use std::path::Path;

use seelen_core::system_state::{
    JumpListCategory, JumpListCategoryKind, JumpListEntry, JumpListEntrySource,
};
use slu_utils::windows::Com;
use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        Storage::EnhancedStorage::PKEY_AppUserModel_IsDestListSeparator,
        System::Com::{IPersistStream, IStream},
        UI::Shell::{IShellLinkW, PropertiesSystem::IPropertyStore, SHCreateMemStream, ShellLink},
    },
    core::{GUID, Interface},
};

use crate::{error::Result, windows_api::WindowsApi};

use super::extract_shell_link_entry;

const CUSTOM_DEST_FOOTER: u32 = 0xBABF_FBAB;
const CUSTOM_HEADER_LEN: usize = 12;
const MAX_ITEMS_PER_CATEGORY: usize = 10;

pub struct CustomJumpList {
    pub categories: Vec<JumpListCategory>,
    /// Automatic category preference declared by `KnownCategory` (`1` Frequent, `2` Recent).
    pub known_categories: Vec<JumpListCategoryKind>,
}

pub fn read_custom_destinations(app_id: &str, path: &Path) -> Result<CustomJumpList> {
    let bytes = std::fs::read(path)?;
    let (_, category_count) = parse_custom_header(&bytes)?;

    Com::run_with_context(|| {
        let stream = unsafe { SHCreateMemStream(Some(&bytes[CUSTOM_HEADER_LEN..])) }
            .ok_or("Failed to create memory stream for customDestinations-ms")?;

        let mut categories = Vec::new();
        let mut known_categories = Vec::new();

        for cat_idx in 0..category_count {
            let cat_type = read_u32(&stream)?;
            match cat_type {
                // Custom named category: u16 char count + UTF-16LE title + u32 item count + ShellLinks
                0 => {
                    let title_chars = read_u16(&stream)? as usize;
                    let mut utf16 = Vec::with_capacity(title_chars.min(4096));
                    for _ in 0..title_chars {
                        utf16.push(read_u16(&stream)?);
                    }
                    let raw_title = String::from_utf16_lossy(&utf16);
                    let title = if raw_title.starts_with('@') {
                        WindowsApi::resolve_indirect_string(&raw_title).unwrap_or(raw_title)
                    } else {
                        raw_title
                    };

                    let items = read_category_items(&stream, app_id, cat_idx)?;
                    if !items.is_empty() {
                        categories.push(JumpListCategory {
                            kind: JumpListCategoryKind::Custom,
                            title: Some(title),
                            items,
                        });
                    }
                }
                // Known category: 1 = Frequent, 2 = Recent
                1 => {
                    let known = read_u32(&stream)?;
                    match known {
                        1 => known_categories.push(JumpListCategoryKind::Frequent),
                        2 => known_categories.push(JumpListCategoryKind::Recent),
                        _ => {}
                    }
                }
                // Tasks category: u32 item count + ShellLinks
                2 => {
                    let items = read_category_items(&stream, app_id, cat_idx)?;
                    if !items.is_empty() {
                        categories.push(JumpListCategory {
                            kind: JumpListCategoryKind::Tasks,
                            title: None,
                            items,
                        });
                    }
                }
                other => {
                    log::debug!(
                        "Stopping customDestinations-ms parse at unknown category type {other}"
                    );
                    break;
                }
            }

            let footer = read_u32(&stream)?;
            if footer != CUSTOM_DEST_FOOTER {
                log::debug!("Unexpected customDestinations-ms category footer 0x{footer:08x}");
                break;
            }
        }

        Ok(CustomJumpList {
            categories,
            known_categories,
        })
    })
}

/// Validates and extracts `(version, category_count)` from a `.customDestinations-ms` header.
pub(crate) fn parse_custom_header(bytes: &[u8]) -> Result<(u32, u32)> {
    if bytes.len() < CUSTOM_HEADER_LEN {
        return Err("customDestinations-ms file too short".into());
    }
    let version = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    let category_count = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    if version != 2 {
        return Err(format!("Unsupported customDestinations-ms version: {version}").into());
    }
    Ok((version, category_count))
}

/// Loads a specific `Custom` ShellLink entry so its PIDL can be executed if `target_path` is empty.
pub(crate) fn load_custom_shell_link(
    path: &Path,
    category_index: u32,
    item_index: u32,
) -> Result<IShellLinkW> {
    let bytes = std::fs::read(path)?;
    let (_, category_count) = parse_custom_header(&bytes)?;
    let stream = unsafe { SHCreateMemStream(Some(&bytes[CUSTOM_HEADER_LEN..])) }
        .ok_or("Failed to create memory stream for customDestinations-ms")?;

    for cat_idx in 0..category_count {
        let cat_type = read_u32(&stream)?;
        match cat_type {
            0 => {
                let title_chars = read_u16(&stream)? as usize;
                for _ in 0..title_chars {
                    let _ = read_u16(&stream)?;
                }
            }
            1 => {
                let _ = read_u32(&stream)?;
                if read_u32(&stream)? != CUSTOM_DEST_FOOTER {
                    break;
                }
                continue;
            }
            2 => {}
            _ => break,
        }

        let count = read_u32(&stream)?;
        for idx in 0..count {
            let link = read_serialized_shell_link(&stream)?;
            if cat_idx == category_index && idx == item_index {
                return Ok(link);
            }
        }

        if read_u32(&stream)? != CUSTOM_DEST_FOOTER {
            break;
        }
    }

    Err("Custom Jump List entry not found".into())
}

fn read_category_items(stream: &IStream, app_id: &str, cat_idx: u32) -> Result<Vec<JumpListEntry>> {
    let count = read_u32(stream)?;
    let mut entries = Vec::new();
    for item_idx in 0..count {
        let link = read_serialized_shell_link(stream)?;
        if entries.len() >= MAX_ITEMS_PER_CATEGORY {
            continue;
        }
        if is_separator_link(&link) {
            continue;
        }
        let Some(extracted) = extract_shell_link_entry(&link, None) else {
            continue;
        };
        entries.push(JumpListEntry {
            id: format!("custom:{app_id}:{cat_idx}:{item_idx}"),
            title: extracted.title,
            description: extracted.description,
            target_path: extracted.target_path,
            arguments: extracted.arguments,
            working_dir: extracted.working_dir,
            icon_path: extracted.icon_path,
            removable: false,
            source: JumpListEntrySource::Custom {
                app_id: app_id.to_owned(),
                category_index: cat_idx,
                item_index: item_idx,
            },
        });
    }
    Ok(entries)
}

fn read_serialized_shell_link(stream: &IStream) -> Result<IShellLinkW> {
    let clsid = read_guid(stream)?;
    if clsid != ShellLink {
        return Err(format!("Unexpected Jump List CLSID: {clsid:?}").into());
    }
    let link: IShellLinkW = Com::create_instance(&ShellLink)?;
    let persist: IPersistStream = link.cast()?;
    unsafe { persist.Load(stream)? };
    Ok(link)
}

fn is_separator_link(link: &IShellLinkW) -> bool {
    let Ok(store) = link.cast::<IPropertyStore>() else {
        return false;
    };
    let key: PROPERTYKEY = PKEY_AppUserModel_IsDestListSeparator;
    let Ok(prop) = (unsafe { store.GetValue(&key) }) else {
        return false;
    };
    bool::try_from(&prop).unwrap_or(false)
}

fn read_exact_bytes(stream: &IStream, buf: &mut [u8]) -> Result<()> {
    let mut read = 0u32;
    let hr = unsafe {
        stream.Read(
            buf.as_mut_ptr() as *mut _,
            buf.len() as u32,
            Some(&mut read),
        )
    };
    hr.ok()?;
    if read as usize != buf.len() {
        return Err("Unexpected EOF reading customDestinations-ms stream".into());
    }
    Ok(())
}

fn read_u16(stream: &IStream) -> Result<u16> {
    let mut buf = [0u8; 2];
    read_exact_bytes(stream, &mut buf)?;
    Ok(u16::from_le_bytes(buf))
}

fn read_u32(stream: &IStream) -> Result<u32> {
    let mut buf = [0u8; 4];
    read_exact_bytes(stream, &mut buf)?;
    Ok(u32::from_le_bytes(buf))
}

fn read_guid(stream: &IStream) -> Result<GUID> {
    let mut b = [0u8; 16];
    read_exact_bytes(stream, &mut b)?;
    Ok(GUID::from_values(
        u32::from_le_bytes(b[0..4].try_into().unwrap()),
        u16::from_le_bytes(b[4..6].try_into().unwrap()),
        u16::from_le_bytes(b[6..8].try_into().unwrap()),
        b[8..16].try_into().unwrap(),
    ))
}

#[cfg(test)]
mod tests {
    use super::{CUSTOM_DEST_FOOTER, parse_custom_header};

    #[test]
    fn parses_valid_custom_header() {
        let mut data = Vec::new();
        data.extend_from_slice(&2u32.to_le_bytes());
        data.extend_from_slice(&3u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(parse_custom_header(&data).unwrap(), (2, 3));
        assert_eq!(CUSTOM_DEST_FOOTER, 0xBABF_FBAB);
    }

    #[test]
    fn rejects_short_or_wrong_version_custom_header() {
        assert!(parse_custom_header(&[2, 0, 0, 0]).is_err());

        let mut bad_ver = [0u8; 12];
        bad_ver[0..4].copy_from_slice(&99u32.to_le_bytes());
        assert!(parse_custom_header(&bad_ver).is_err());
    }
}
