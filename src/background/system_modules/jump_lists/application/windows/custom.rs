//! Reads Windows `.customDestinations-ms` Jump Lists (Custom, Known, and Tasks categories).

use std::path::Path;

use seelen_core::system_state::{
    JumpListCategory, JumpListCategoryKind, JumpListEntry, JumpListEntrySource,
};
use slu_utils::windows::Com;
use windows::{
    Win32::{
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
    /// Automatic category the app asked for (`Recent` or `Frequent`), if any.
    pub known_category: Option<JumpListCategoryKind>,
}

/// File layout: header, then per category a `u32` type, its data and a footer.
pub fn read_custom_destinations(app_id: &str, path: &Path) -> Result<CustomJumpList> {
    let bytes = std::fs::read(path)?;
    let category_count = parse_custom_header(&bytes)?;

    Com::run_with_context(|| {
        let stream = unsafe { SHCreateMemStream(Some(&bytes[CUSTOM_HEADER_LEN..])) }
            .ok_or("Failed to create memory stream for customDestinations-ms")?;

        let mut list = CustomJumpList {
            categories: Vec::new(),
            known_category: None,
        };

        for _ in 0..category_count {
            let (kind, title) = match read_u32(&stream)? {
                // custom category: u16 char count + UTF-16 title, then the items
                0 => {
                    let len = read_u16(&stream)?;
                    let title: Vec<u16> =
                        (0..len).map(|_| read_u16(&stream)).collect::<Result<_>>()?;
                    let title = String::from_utf16_lossy(&title);
                    let title = WindowsApi::resolve_indirect_string(&title).unwrap_or(title);
                    (JumpListCategoryKind::Custom, Some(title))
                }
                // known category: u32 (1 = Frequent, 2 = Recent), no items
                1 => {
                    list.known_category = match read_u32(&stream)? {
                        1 => Some(JumpListCategoryKind::Frequent),
                        2 => Some(JumpListCategoryKind::Recent),
                        _ => list.known_category,
                    };
                    (JumpListCategoryKind::Recent, None)
                }
                2 => (JumpListCategoryKind::Tasks, None),
                other => {
                    log::debug!("Unknown customDestinations-ms category type {other}");
                    break;
                }
            };

            if kind != JumpListCategoryKind::Recent {
                let items = read_category_items(&stream, app_id)?;
                if !items.is_empty() {
                    list.categories
                        .push(JumpListCategory { kind, title, items });
                }
            }

            if read_u32(&stream)? != CUSTOM_DEST_FOOTER {
                log::debug!("Unexpected customDestinations-ms category footer");
                break;
            }
        }
        Ok(list)
    })
}

/// Validates a `.customDestinations-ms` header and returns its category count.
fn parse_custom_header(bytes: &[u8]) -> Result<u32> {
    let header = bytes
        .get(..CUSTOM_HEADER_LEN)
        .ok_or("customDestinations-ms file too short")?;
    let version = u32::from_le_bytes(header[0..4].try_into()?);
    if version != 2 {
        return Err(format!("Unsupported customDestinations-ms version: {version}").into());
    }
    Ok(u32::from_le_bytes(header[4..8].try_into()?))
}

/// `u32` item count followed by serialized shell links (CLSID + link data).
fn read_category_items(stream: &IStream, app_id: &str) -> Result<Vec<JumpListEntry>> {
    let count = read_u32(stream)?;
    let mut entries = Vec::new();
    for idx in 0..count {
        // every link must be read to advance the stream, even the ones not shown
        let b = read_bytes::<16>(stream)?;
        let clsid = GUID::from_values(
            u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            u16::from_le_bytes([b[4], b[5]]),
            u16::from_le_bytes([b[6], b[7]]),
            [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]],
        );
        if clsid != ShellLink {
            return Err(format!("Unexpected Jump List CLSID: {clsid:?}").into());
        }
        let link: IShellLinkW = Com::create_instance(&ShellLink)?;
        unsafe { link.cast::<IPersistStream>()?.Load(stream)? };

        if entries.len() >= MAX_ITEMS_PER_CATEGORY || is_separator(&link) {
            continue;
        }
        let Some(extracted) = extract_shell_link_entry(&link, None) else {
            continue;
        };
        entries.push(JumpListEntry {
            id: format!("custom:{app_id}:{}:{idx}", extracted.title),
            title: extracted.title,
            description: extracted.description,
            target_path: extracted.target_path,
            arguments: extracted.arguments,
            working_dir: extracted.working_dir,
            icon_path: extracted.icon_path,
            source: JumpListEntrySource::Custom {
                app_id: app_id.to_owned(),
            },
        });
    }
    Ok(entries)
}

fn is_separator(link: &IShellLinkW) -> bool {
    link.cast::<IPropertyStore>()
        .and_then(|store| unsafe { store.GetValue(&PKEY_AppUserModel_IsDestListSeparator) })
        .is_ok_and(|prop| bool::try_from(&prop).unwrap_or(false))
}

fn read_bytes<const N: usize>(stream: &IStream) -> Result<[u8; N]> {
    let mut buf = [0u8; N];
    let mut read = 0u32;
    unsafe { stream.Read(buf.as_mut_ptr() as *mut _, N as u32, Some(&mut read)) }.ok()?;
    if read as usize != N {
        return Err("Unexpected EOF reading customDestinations-ms stream".into());
    }
    Ok(buf)
}

fn read_u16(stream: &IStream) -> Result<u16> {
    Ok(u16::from_le_bytes(read_bytes(stream)?))
}

fn read_u32(stream: &IStream) -> Result<u32> {
    Ok(u32::from_le_bytes(read_bytes(stream)?))
}

#[cfg(test)]
mod tests {
    use super::parse_custom_header;

    #[test]
    fn parses_custom_header() {
        let mut data = [0u8; 12];
        data[0..4].copy_from_slice(&2u32.to_le_bytes());
        data[4..8].copy_from_slice(&3u32.to_le_bytes());
        assert_eq!(parse_custom_header(&data).unwrap(), 3);

        assert!(parse_custom_header(&[2, 0, 0, 0]).is_err());
        data[0..4].copy_from_slice(&99u32.to_le_bytes());
        assert!(parse_custom_header(&data).is_err());
    }
}
