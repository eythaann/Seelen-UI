//! Reads and mutates Windows `.automaticDestinations-ms` Jump Lists.
//!
//! Recent/Frequent come from the public `IApplicationDocumentLists`, which applies the shell's own
//! ordering. Pinned entries have no public API, so they are read from the file's `DestList` stream.

use std::path::Path;

use seelen_core::system_state::{
    JumpListCategory, JumpListCategoryKind, JumpListEntry, JumpListEntrySource,
};
use slu_utils::windows::{Com, WindowsString};
use windows::Win32::{
    System::Com::{
        IPersistStream, IStream, STATFLAG_NONAME, STATSTG, STGM_READ, STGM_SHARE_DENY_WRITE,
        STGM_SHARE_EXCLUSIVE,
        StructuredStorage::{IStorage, StgOpenStorage},
    },
    UI::Shell::{
        ADLT_FREQUENT, ADLT_RECENT, APPDOCLISTTYPE, ApplicationDestinations,
        ApplicationDocumentLists, Common::IObjectArray, IApplicationDestinations,
        IApplicationDocumentLists, IShellLinkW, ShellLink,
    },
};
use windows_core::{IUnknown, Interface};

use crate::error::Result;

use super::{
    ExtractedLink, destination_key, extract_destination, extract_shell_link_entry,
    is_same_destination, pinning::AutomaticDestinationList,
};

const MAX_DEST_LIST_BYTES: usize = 16 * 1024 * 1024;
const DEST_LIST_STREAM: &str = "DestList";

// `DestList` stream layout (undocumented, no SDK constants exist for it).
const DEST_LIST_HEADER_LEN: usize = 32;
const HEADER_VERSION_OFFSET: usize = 0;
const HEADER_TOTAL_ENTRIES_OFFSET: usize = 4;
/// Windows 7 / 8 layout.
const DEST_LIST_V1: u32 = 1;
/// First Windows 10 layout, later versions keep the same entry layout.
const DEST_LIST_V3: u32 = 3;
/// Entry fixed part length, followed by the u16 path length and the UTF-16 path.
const ENTRY_FIXED_LEN_V1: usize = 112;
const ENTRY_FIXED_LEN_V3: usize = 128;
/// Bytes after the path, only since v3.
const ENTRY_TRAILER_LEN_V3: usize = 4;
const ENTRY_ID_OFFSET: usize = 88;
const ENTRY_PIN_STATUS_OFFSET: usize = 108;

pub struct AutomaticJumpList {
    pub pinned: Option<JumpListCategory>,
    /// The known category (Recent or Frequent) the app shows, if any.
    pub known: Option<JumpListCategory>,
}

/// Entry of the `DestList` stream, the index of the file.
#[derive(Debug, Clone, PartialEq)]
struct DestListEntry {
    /// Its link is stored in a stream named after this id in hex.
    entry_id: u64,
    /// Position in the pinned list, negative if not pinned.
    pin_status: i32,
    path: String,
}

impl DestListEntry {
    fn is_pinned(&self) -> bool {
        self.pin_status >= 0
    }

    fn stream_name(&self) -> String {
        format!("{:x}", self.entry_id)
    }
}

/// `known_kind` is the automatic category the app shows (Recent or Frequent), `None` if it shows
/// none; `max_items` caps it.
pub fn read_automatic_destinations(
    app_id: &str,
    path: &Path,
    known_kind: Option<JumpListCategoryKind>,
    max_items: u32,
) -> Result<AutomaticJumpList> {
    Com::run_with_context(|| {
        let pinned = read_pinned(app_id, path).unwrap_or_else(|err| {
            log::debug!("Failed to read pinned Jump List entries of {app_id}: {err}");
            Vec::new()
        });

        let known = known_kind.map(|kind| {
            // the shell's list includes the pinned entries, ask for enough to fill `max_items` without them
            let requested = max_items.saturating_add(pinned.len() as u32);
            let mut entries = read_known_category(app_id, kind, requested).unwrap_or_else(|err| {
                log::debug!("Failed to read {kind:?} Jump List entries of {app_id}: {err}");
                Vec::new()
            });
            entries.retain(|e| !pinned.iter().any(|p| is_same_entry(p, e)));
            entries.truncate(max_items as usize);
            (kind, entries)
        });

        Ok(AutomaticJumpList {
            pinned: to_category(JumpListCategoryKind::Pinned, pinned),
            known: known.and_then(|(kind, entries)| to_category(kind, entries)),
        })
    })
}

/// Removes `entry` (pinned, recent or frequent) from the Jump List of `app_id`.
pub fn remove_automatic_entry(app_id: &str, path: &Path, entry: &JumpListEntry) -> Result<()> {
    Com::run_with_context(|| {
        // found before `RemoveDestination`, which opens the file for writing (storage released)
        let destination =
            find_destination(app_id, path, entry)?.ok_or("Jump List entry no longer exists")?;
        let dests: IApplicationDestinations = Com::create_instance(&ApplicationDestinations)?;
        unsafe {
            dests.SetAppID(WindowsString::from_str(app_id).as_pcwstr())?;
            dests.RemoveDestination(&destination)?;
        }
        Ok(())
    })
}

/// Pins `entry` at the end of the pinned list of `app_id`, or unpins it back to Recent/Frequent.
pub fn set_automatic_entry_pinned(
    app_id: &str,
    path: &Path,
    entry: &JumpListEntry,
    pinned: bool,
) -> Result<()> {
    Com::run_with_context(|| {
        // found before pinning, which opens the file for writing (storage released)
        let destination =
            find_destination(app_id, path, entry)?.ok_or("Jump List entry no longer exists")?;
        AutomaticDestinationList::open(app_id)?.set_pinned(&destination, pinned)
    })
}

fn read_known_category(
    app_id: &str,
    kind: JumpListCategoryKind,
    max_items: u32,
) -> Result<Vec<JumpListEntry>> {
    let list_type = match kind {
        JumpListCategoryKind::Frequent => ADLT_FREQUENT,
        _ => ADLT_RECENT,
    };
    Ok(document_list(app_id, list_type, max_items)?
        .iter()
        .enumerate()
        .filter_map(|(idx, object)| {
            let extracted = extract_destination(object)?;
            Some(to_entry(app_id, format!("{kind:?}:{idx}"), extracted))
        })
        .collect())
}

fn read_pinned(app_id: &str, path: &Path) -> Result<Vec<JumpListEntry>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let storage = open_storage(path)?;
    let mut pinned: Vec<_> = read_dest_list(&storage)?
        .into_iter()
        .filter(DestListEntry::is_pinned)
        .collect();
    pinned.sort_by_key(|e| e.pin_status);

    Ok(pinned
        .iter()
        .enumerate()
        .filter_map(|(idx, raw)| {
            let link = load_link(&storage, &raw.stream_name()).ok()?;
            let fallback_path = Some(raw.path.as_str()).filter(|p| !p.is_empty());
            let extracted = extract_shell_link_entry(&link, fallback_path)?;
            Some(to_entry(app_id, format!("Pinned:{idx}"), extracted))
        })
        .collect())
}

/// The shell object of `entry`. Destinations carry no stable id, so they are matched by target and
/// arguments, first in the shell's list (public API, includes the pinned ones), then in the `DestList`.
fn find_destination(app_id: &str, path: &Path, entry: &JumpListEntry) -> Result<Option<IUnknown>> {
    let storage = open_storage(path)?;
    let dest_list = read_dest_list(&storage)?;

    let total = dest_list.len() as u32;
    if total > 0
        && let Some(found) = document_list(app_id, ADLT_RECENT, total)?
            .into_iter()
            .find(|object| {
                extract_destination(object).is_some_and(|e| is_same_destination(&e, entry))
            })
    {
        return Ok(Some(found));
    }

    Ok(dest_list
        .iter()
        .filter(|e| e.is_pinned())
        .filter_map(|raw| load_link(&storage, &raw.stream_name()).ok())
        .find(|link| {
            extract_shell_link_entry(link, None).is_some_and(|e| is_same_destination(&e, entry))
        })
        .and_then(|link| link.cast::<IUnknown>().ok()))
}

/// Recent or Frequent destinations of `app_id` as the shell orders them (`IShellItem`/`IShellLinkW`).
fn document_list(app_id: &str, list_type: APPDOCLISTTYPE, max_items: u32) -> Result<Vec<IUnknown>> {
    let lists: IApplicationDocumentLists = Com::create_instance(&ApplicationDocumentLists)?;
    let app_id = WindowsString::from_str(app_id);
    let array: IObjectArray = unsafe {
        lists.SetAppID(app_id.as_pcwstr())?;
        lists.GetList(list_type, max_items)?
    };
    let count = unsafe { array.GetCount()? };
    Ok((0..count)
        .filter_map(|idx| unsafe { array.GetAt::<IUnknown>(idx) }.ok())
        .collect())
}

fn to_category(kind: JumpListCategoryKind, items: Vec<JumpListEntry>) -> Option<JumpListCategory> {
    (!items.is_empty()).then_some(JumpListCategory {
        kind,
        title: None,
        items,
    })
}

fn to_entry(app_id: &str, local_id: String, extracted: ExtractedLink) -> JumpListEntry {
    JumpListEntry {
        id: format!("auto:{app_id}:{local_id}"),
        title: extracted.title,
        description: extracted.description,
        target_path: extracted.target_path,
        arguments: extracted.arguments,
        working_dir: extracted.working_dir,
        icon_path: extracted.icon_path,
        source: JumpListEntrySource::Automatic {
            app_id: app_id.to_owned(),
        },
    }
}

fn is_same_entry(a: &JumpListEntry, b: &JumpListEntry) -> bool {
    destination_key(&a.target_path, &a.arguments) == destination_key(&b.target_path, &b.arguments)
}

fn open_storage(path: &Path) -> Result<IStorage> {
    let path = WindowsString::from_os_string(path.as_os_str());
    Ok(unsafe {
        StgOpenStorage(
            path.as_pcwstr(),
            None,
            STGM_READ | STGM_SHARE_DENY_WRITE,
            None,
            0,
        )?
    })
}

fn open_stream(storage: &IStorage, name: &str) -> Result<IStream> {
    let name = WindowsString::from_str(name);
    Ok(unsafe { storage.OpenStream(name.as_pcwstr(), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0)? })
}

fn load_link(storage: &IStorage, stream_name: &str) -> Result<IShellLinkW> {
    let link: IShellLinkW = Com::create_instance(&ShellLink)?;
    unsafe {
        link.cast::<IPersistStream>()?
            .Load(&open_stream(storage, stream_name)?)?
    };
    Ok(link)
}

fn read_dest_list(storage: &IStorage) -> Result<Vec<DestListEntry>> {
    parse_dest_list(&read_stream_bytes(&open_stream(
        storage,
        DEST_LIST_STREAM,
    )?)?)
}

fn read_stream_bytes(stream: &IStream) -> Result<Vec<u8>> {
    let mut stat = STATSTG::default();
    unsafe { stream.Stat(&mut stat, STATFLAG_NONAME)? };
    let mut buf = vec![0u8; (stat.cbSize as usize).min(MAX_DEST_LIST_BYTES)];
    let mut read = 0u32;
    unsafe {
        stream
            .Read(
                buf.as_mut_ptr() as *mut _,
                buf.len() as u32,
                Some(&mut read),
            )
            .ok()?
    };
    buf.truncate(read as usize);
    Ok(buf)
}

/// Parses a Windows `DestList` stream buffer (v1 and v3+ layouts).
fn parse_dest_list(bytes: &[u8]) -> Result<Vec<DestListEntry>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.len() < DEST_LIST_HEADER_LEN {
        return Err("DestList header too short".into());
    }

    let version = u32::from_le_bytes(read_bytes(bytes, HEADER_VERSION_OFFSET)?);
    let total_entries = u32::from_le_bytes(read_bytes(bytes, HEADER_TOTAL_ENTRIES_OFFSET)?);
    let (fixed_len, trailer_len) = match version {
        DEST_LIST_V1 => (ENTRY_FIXED_LEN_V1, 0),
        v if v >= DEST_LIST_V3 => (ENTRY_FIXED_LEN_V3, ENTRY_TRAILER_LEN_V3),
        _ => return Err(format!("Unsupported DestList version: {version}").into()),
    };

    let mut entries = Vec::new();
    let mut offset = DEST_LIST_HEADER_LEN;
    for _ in 0..total_entries {
        let path_len = u16::from_le_bytes(read_bytes(bytes, offset + fixed_len)?) as usize;
        let path_start = offset + fixed_len + size_of::<u16>();
        let path_end = path_start + path_len * size_of::<u16>();
        let path_bytes = bytes
            .get(path_start..path_end)
            .ok_or("Truncated DestList entry")?;
        let units: Vec<u16> = path_bytes
            .chunks_exact(size_of::<u16>())
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();

        entries.push(DestListEntry {
            entry_id: u64::from_le_bytes(read_bytes(bytes, offset + ENTRY_ID_OFFSET)?),
            pin_status: i32::from_le_bytes(read_bytes(bytes, offset + ENTRY_PIN_STATUS_OFFSET)?),
            path: String::from_utf16_lossy(&units)
                .trim_end_matches('\0')
                .to_owned(),
        });
        offset = path_end + trailer_len;
    }
    Ok(entries)
}

fn read_bytes<const N: usize>(bytes: &[u8], offset: usize) -> Result<[u8; N]> {
    Ok(bytes
        .get(offset..offset + N)
        .and_then(|slice| slice.try_into().ok())
        .ok_or("DestList read out of bounds")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(entry_id: u64, pin_status: i32) -> DestListEntry {
        DestListEntry {
            entry_id,
            pin_status,
            path: format!(r"C:\Work\file_{entry_id}.txt"),
        }
    }

    fn dest_list(version: u32, entries: &[DestListEntry]) -> Vec<u8> {
        fn write(buf: &mut [u8], offset: usize, bytes: &[u8]) {
            buf[offset..offset + bytes.len()].copy_from_slice(bytes);
        }

        let (fixed_len, trailer_len) = if version == DEST_LIST_V1 {
            (ENTRY_FIXED_LEN_V1, 0)
        } else {
            (ENTRY_FIXED_LEN_V3, ENTRY_TRAILER_LEN_V3)
        };
        let mut buf = vec![0u8; DEST_LIST_HEADER_LEN];
        write(&mut buf, HEADER_VERSION_OFFSET, &version.to_le_bytes());
        write(
            &mut buf,
            HEADER_TOTAL_ENTRIES_OFFSET,
            &(entries.len() as u32).to_le_bytes(),
        );
        for entry in entries {
            let start = buf.len();
            buf.resize(start + fixed_len, 0);
            write(
                &mut buf,
                start + ENTRY_ID_OFFSET,
                &entry.entry_id.to_le_bytes(),
            );
            write(
                &mut buf,
                start + ENTRY_PIN_STATUS_OFFSET,
                &entry.pin_status.to_le_bytes(),
            );
            let units: Vec<u16> = entry.path.encode_utf16().collect();
            buf.extend_from_slice(&(units.len() as u16).to_le_bytes());
            units
                .iter()
                .for_each(|u| buf.extend_from_slice(&u.to_le_bytes()));
            buf.resize(buf.len() + trailer_len, 0);
        }
        buf
    }

    #[test]
    fn parses_v1_and_v4_dest_lists() {
        let v4 = [entry(0x1a, 0), entry(0x2b, -1)];
        assert_eq!(parse_dest_list(&dest_list(4, &v4)).unwrap(), v4);

        let v1 = [entry(7, -1)];
        assert_eq!(parse_dest_list(&dest_list(DEST_LIST_V1, &v1)).unwrap(), v1);
    }

    #[test]
    fn rejects_truncated_or_unsupported_dest_list() {
        assert_eq!(parse_dest_list(&[]).unwrap().len(), 0);
        assert!(parse_dest_list(&[1, 2, 3]).is_err());
        assert!(parse_dest_list(&dest_list(2, &[])).is_err());

        let mut truncated = dest_list(4, &[entry(1, -1)]);
        truncated.truncate(truncated.len() - 8);
        assert!(parse_dest_list(&truncated).is_err());
    }

    #[test]
    fn names_link_streams_in_hex_and_detects_pins() {
        assert_eq!(entry(0x1a, 0).stream_name(), "1a");
        assert!(entry(1, 0).is_pinned());
        assert!(!entry(1, -1).is_pinned());
    }
}
