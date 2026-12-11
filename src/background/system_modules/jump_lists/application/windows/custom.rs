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
        UI::Shell::{
            IShellLinkW, KDC_FREQUENT, KDC_RECENT, KNOWNDESTCATEGORY,
            PropertiesSystem::IPropertyStore, SHCreateMemStream, ShellLink,
        },
    },
    core::{GUID, Interface},
};

use crate::{error::Result, windows_api::WindowsApi};

use super::{extract_shell_link_entry, is_same_destination, pinning::AutomaticDestinationList};

// `.customDestinations-ms` layout (undocumented, no SDK constants exist for it).
const CUSTOM_DEST_VERSION: u32 = 2;
const CUSTOM_HEADER_LEN: usize = 12;
const CUSTOM_HEADER_VERSION_OFFSET: usize = 0;
const CUSTOM_HEADER_CATEGORY_COUNT_OFFSET: usize = 4;
const CUSTOM_DEST_FOOTER: u32 = 0xBABF_FBAB;
/// Category written by `ICustomDestinationList::AppendCategory`.
const CATEGORY_TYPE_CUSTOM: u32 = 0;
/// Category written by `ICustomDestinationList::AppendKnownCategory`, followed by its `KNOWNDESTCATEGORY`.
const CATEGORY_TYPE_KNOWN: u32 = 1;
/// Category written by `ICustomDestinationList::AddUserTasks`.
const CATEGORY_TYPE_TASKS: u32 = 2;

pub struct CustomJumpList {
    pub categories: Vec<JumpListCategory>,
    /// Automatic category the app asked for (`Recent` or `Frequent`), if any.
    pub known_category: Option<JumpListCategoryKind>,
}

/// Custom Jump List as stored, with the raw links of each category.
struct RawCustomList {
    categories: Vec<RawCategory>,
    known_category: Option<JumpListCategoryKind>,
}

struct RawCategory {
    /// `Custom` or `Tasks`.
    kind: JumpListCategoryKind,
    title: Option<String>,
    /// Separators already skipped.
    links: Vec<IShellLinkW>,
}

pub fn read_custom_destinations(app_id: &str, path: &Path) -> Result<CustomJumpList> {
    Com::run_with_context(|| {
        let raw = read_raw_custom_list(path)?;
        let categories = raw
            .categories
            .into_iter()
            .filter_map(|category| {
                let items: Vec<_> = category
                    .links
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, link)| to_entry(app_id, idx, link))
                    .collect();
                (!items.is_empty()).then_some(JumpListCategory {
                    kind: category.kind,
                    title: category.title,
                    items,
                })
            })
            .collect();
        Ok(CustomJumpList {
            categories,
            known_category: raw.known_category,
        })
    })
}

/// Pins `entry`, an item of a custom category, to the automatic list of `app_id` (as the taskbar
/// does, the pinned copy then lives in the automatic file).
pub fn pin_custom_entry(app_id: &str, path: &Path, entry: &JumpListEntry) -> Result<()> {
    Com::run_with_context(|| {
        let link = read_raw_custom_list(path)?
            .categories
            .into_iter()
            .filter(|c| c.kind == JumpListCategoryKind::Custom)
            .flat_map(|c| c.links)
            .find(|link| {
                extract_shell_link_entry(link, None).is_some_and(|e| is_same_destination(&e, entry))
            })
            .ok_or("Jump List entry no longer exists")?;
        AutomaticDestinationList::open(app_id)?.set_pinned(&link.cast()?, true)
    })
}

/// File layout: header, then per category a `u32` type, its data and a footer. Must run in a COM
/// context.
fn read_raw_custom_list(path: &Path) -> Result<RawCustomList> {
    let bytes = std::fs::read(path)?;
    let category_count = parse_custom_header(&bytes)?;
    let stream = unsafe { SHCreateMemStream(Some(&bytes[CUSTOM_HEADER_LEN..])) }
        .ok_or("Failed to create memory stream for customDestinations-ms")?;

    let mut list = RawCustomList {
        categories: Vec::new(),
        known_category: None,
    };

    for _ in 0..category_count {
        let category = match read_u32(&stream)? {
            // u16 char count + UTF-16 title, then the items
            CATEGORY_TYPE_CUSTOM => {
                let len = read_u16(&stream)?;
                let title: Vec<u16> = (0..len).map(|_| read_u16(&stream)).collect::<Result<_>>()?;
                let title = String::from_utf16_lossy(&title);
                let title = WindowsApi::resolve_indirect_string(&title).unwrap_or(title);
                Some((JumpListCategoryKind::Custom, Some(title)))
            }
            // `KNOWNDESTCATEGORY` as u32, no items (they live in the automatic file)
            CATEGORY_TYPE_KNOWN => {
                list.known_category = match KNOWNDESTCATEGORY(read_u32(&stream)? as i32) {
                    KDC_FREQUENT => Some(JumpListCategoryKind::Frequent),
                    KDC_RECENT => Some(JumpListCategoryKind::Recent),
                    _ => list.known_category,
                };
                None
            }
            CATEGORY_TYPE_TASKS => Some((JumpListCategoryKind::Tasks, None)),
            other => {
                log::debug!("Unknown customDestinations-ms category type {other}");
                break;
            }
        };

        if let Some((kind, title)) = category {
            let links = read_category_links(&stream)?;
            list.categories.push(RawCategory { kind, title, links });
        }

        if read_u32(&stream)? != CUSTOM_DEST_FOOTER {
            log::debug!("Unexpected customDestinations-ms category footer");
            break;
        }
    }
    Ok(list)
}

/// Validates a `.customDestinations-ms` header and returns its category count.
fn parse_custom_header(bytes: &[u8]) -> Result<u32> {
    let header = bytes
        .get(..CUSTOM_HEADER_LEN)
        .ok_or("customDestinations-ms file too short")?;
    let version = header_u32(header, CUSTOM_HEADER_VERSION_OFFSET)?;
    if version != CUSTOM_DEST_VERSION {
        return Err(format!("Unsupported customDestinations-ms version: {version}").into());
    }
    header_u32(header, CUSTOM_HEADER_CATEGORY_COUNT_OFFSET)
}

fn header_u32(header: &[u8], offset: usize) -> Result<u32> {
    let bytes = header
        .get(offset..offset + size_of::<u32>())
        .ok_or("customDestinations-ms header read out of bounds")?;
    Ok(u32::from_le_bytes(bytes.try_into()?))
}

/// `u32` item count followed by serialized shell links (CLSID + link data), separators skipped.
fn read_category_links(stream: &IStream) -> Result<Vec<IShellLinkW>> {
    let count = read_u32(stream)?;
    let mut links = Vec::new();
    for _ in 0..count {
        // every link must be read to advance the stream, even the separators
        let b = read_bytes::<{ size_of::<GUID>() }>(stream)?;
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

        if !is_separator(&link) {
            links.push(link);
        }
    }
    Ok(links)
}

fn to_entry(app_id: &str, idx: usize, link: &IShellLinkW) -> Option<JumpListEntry> {
    let extracted = extract_shell_link_entry(link, None)?;
    Some(JumpListEntry {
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
    })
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
    use super::*;

    fn write_u32(buf: &mut [u8], offset: usize, value: u32) {
        buf[offset..offset + size_of::<u32>()].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn parses_custom_header() {
        let mut data = [0u8; CUSTOM_HEADER_LEN];
        write_u32(&mut data, CUSTOM_HEADER_VERSION_OFFSET, CUSTOM_DEST_VERSION);
        write_u32(&mut data, CUSTOM_HEADER_CATEGORY_COUNT_OFFSET, 3);
        assert_eq!(parse_custom_header(&data).unwrap(), 3);

        assert!(parse_custom_header(&CUSTOM_DEST_VERSION.to_le_bytes()).is_err());
        write_u32(&mut data, CUSTOM_HEADER_VERSION_OFFSET, 99);
        assert!(parse_custom_header(&data).is_err());
    }
}
