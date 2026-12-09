//! Reads and mutates Windows `.automaticDestinations-ms` Jump Lists (Pinned and Recent entries).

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
    UI::Shell::{ApplicationDestinations, IApplicationDestinations, IShellLinkW, ShellLink},
};
use windows_core::Interface;

use crate::error::Result;

use super::extract_shell_link_entry;

const MAX_ITEMS_PER_CATEGORY: usize = 10;
const MAX_DEST_LIST_BYTES: usize = 16 * 1024 * 1024;
const DEST_LIST_HEADER_LEN: usize = 32;

pub struct AutomaticJumpList {
    pub pinned: Option<JumpListCategory>,
    pub recent: Option<JumpListCategory>,
}

/// Entry of the `DestList` stream, the index of the file (each entry's link is a stream named
/// after its `entry_id` in hex).
#[derive(Debug, Clone, PartialEq)]
struct DestListEntry {
    entry_id: u64,
    /// Only stored since DestList v3, 0 before.
    access_count: u32,
    last_access_ft: u64,
    /// Position in the pinned list, negative if not pinned.
    pin_status: i32,
    path: String,
}

/// `known_kind` is the automatic category the app asked for (Recent or Frequent).
pub fn read_automatic_destinations(
    app_id: &str,
    path: &Path,
    known_kind: JumpListCategoryKind,
) -> Result<AutomaticJumpList> {
    let kind = match known_kind {
        JumpListCategoryKind::Frequent => JumpListCategoryKind::Frequent,
        _ => JumpListCategoryKind::Recent,
    };

    Com::run_with_context(|| {
        let storage = open_storage(path)?;
        let dest_list = read_stream_bytes(&open_stream(&storage, "DestList")?)?;
        let (mut pinned, mut unpinned): (Vec<_>, Vec<_>) = parse_dest_list(&dest_list)?
            .into_iter()
            .partition(|e| e.pin_status >= 0);
        pinned.sort_by_key(|e| e.pin_status);
        sort_unpinned(&mut unpinned, kind);

        Ok(AutomaticJumpList {
            pinned: load_category(&storage, app_id, JumpListCategoryKind::Pinned, &pinned),
            recent: load_category(&storage, app_id, kind, &unpinned),
        })
    })
}

pub fn remove_automatic_entry(auto_file: &Path, app_id: &str, stream_name: &str) -> Result<()> {
    Com::run_with_context(|| {
        // The storage must be released before `RemoveDestination`, which opens the file for writing.
        let link = load_link(&open_storage(auto_file)?, stream_name)?;
        let dests: IApplicationDestinations = Com::create_instance(&ApplicationDestinations)?;
        unsafe {
            dests.SetAppID(WindowsString::from_str(app_id).as_pcwstr())?;
            dests.RemoveDestination(&link)?;
        }
        Ok(())
    })
}

fn load_category(
    storage: &IStorage,
    app_id: &str,
    kind: JumpListCategoryKind,
    entries: &[DestListEntry],
) -> Option<JumpListCategory> {
    let items: Vec<_> = entries
        .iter()
        .filter_map(|raw| load_entry(storage, app_id, raw))
        .take(MAX_ITEMS_PER_CATEGORY)
        .collect();
    (!items.is_empty()).then_some(JumpListCategory {
        kind,
        title: None,
        items,
    })
}

fn load_entry(storage: &IStorage, app_id: &str, raw: &DestListEntry) -> Option<JumpListEntry> {
    let stream_name = format!("{:x}", raw.entry_id);
    let link = load_link(storage, &stream_name).ok()?;
    let extracted =
        extract_shell_link_entry(&link, Some(raw.path.as_str()).filter(|p| !p.is_empty()))?;

    Some(JumpListEntry {
        id: format!("auto:{app_id}:{stream_name}"),
        title: extracted.title,
        description: extracted.description,
        target_path: extracted.target_path,
        arguments: extracted.arguments,
        working_dir: extracted.working_dir,
        icon_path: extracted.icon_path,
        source: JumpListEntrySource::Automatic {
            app_id: app_id.to_owned(),
            stream_name,
        },
    })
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

    let version = u32::from_le_bytes(read_bytes(bytes, 0)?);
    let total_entries = u32::from_le_bytes(read_bytes(bytes, 4)?);
    let (fixed_len, trailer_len) = match version {
        1 => (112, 0),
        v if v >= 3 => (128, 4),
        _ => return Err(format!("Unsupported DestList version: {version}").into()),
    };

    let mut entries = Vec::new();
    let mut offset = DEST_LIST_HEADER_LEN;
    for _ in 0..total_entries {
        let path_len = u16::from_le_bytes(read_bytes(bytes, offset + fixed_len)?) as usize;
        let path_start = offset + fixed_len + 2;
        let path_bytes = bytes
            .get(path_start..path_start + path_len * 2)
            .ok_or("Truncated DestList entry")?;
        let units: Vec<u16> = path_bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();

        entries.push(DestListEntry {
            entry_id: u64::from_le_bytes(read_bytes(bytes, offset + 88)?),
            last_access_ft: u64::from_le_bytes(read_bytes(bytes, offset + 100)?),
            pin_status: i32::from_le_bytes(read_bytes(bytes, offset + 108)?),
            access_count: match version {
                1 => 0,
                _ => u32::from_le_bytes(read_bytes(bytes, offset + 116)?),
            },
            path: String::from_utf16_lossy(&units)
                .trim_end_matches('\0')
                .to_owned(),
        });
        offset = path_start + path_len * 2 + trailer_len;
    }
    Ok(entries)
}

fn read_bytes<const N: usize>(bytes: &[u8], offset: usize) -> Result<[u8; N]> {
    Ok(bytes
        .get(offset..offset + N)
        .and_then(|slice| slice.try_into().ok())
        .ok_or("DestList read out of bounds")?)
}

/// Orders unpinned entries for the `Frequent` (most used first) or `Recent` category.
fn sort_unpinned(entries: &mut [DestListEntry], kind: JumpListCategoryKind) {
    entries.sort_by(|a, b| {
        let by_recency = b.last_access_ft.cmp(&a.last_access_ft);
        match kind {
            JumpListCategoryKind::Frequent => b.access_count.cmp(&a.access_count).then(by_recency),
            _ => by_recency,
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(
        entry_id: u64,
        access_count: u32,
        last_access_ft: u64,
        pin_status: i32,
    ) -> DestListEntry {
        DestListEntry {
            entry_id,
            access_count,
            last_access_ft,
            pin_status,
            path: format!(r"C:\Work\file_{entry_id}.txt"),
        }
    }

    fn dest_list(version: u32, entries: &[DestListEntry]) -> Vec<u8> {
        let (fixed_len, trailer_len) = if version == 1 { (112, 0) } else { (128, 4) };
        let mut buf = vec![0u8; 32];
        buf[0..4].copy_from_slice(&version.to_le_bytes());
        buf[4..8].copy_from_slice(&(entries.len() as u32).to_le_bytes());
        for entry in entries {
            let start = buf.len();
            buf.resize(start + fixed_len, 0);
            buf[start + 88..start + 96].copy_from_slice(&entry.entry_id.to_le_bytes());
            buf[start + 100..start + 108].copy_from_slice(&entry.last_access_ft.to_le_bytes());
            buf[start + 108..start + 112].copy_from_slice(&entry.pin_status.to_le_bytes());
            if version != 1 {
                buf[start + 116..start + 120].copy_from_slice(&entry.access_count.to_le_bytes());
            }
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
        let v4 = [entry(0x1a, 12, 500, 0), entry(0x2b, 2, 900, -1)];
        assert_eq!(parse_dest_list(&dest_list(4, &v4)).unwrap(), v4);

        let v1 = [entry(7, 0, 42, -1)];
        assert_eq!(parse_dest_list(&dest_list(1, &v1)).unwrap(), v1);
    }

    #[test]
    fn rejects_truncated_or_unsupported_dest_list() {
        assert_eq!(parse_dest_list(&[]).unwrap().len(), 0);
        assert!(parse_dest_list(&[1, 2, 3]).is_err());
        assert!(parse_dest_list(&dest_list(2, &[])).is_err());

        let mut truncated = dest_list(4, &[entry(1, 0, 0, -1)]);
        truncated.truncate(truncated.len() - 8);
        assert!(parse_dest_list(&truncated).is_err());
    }

    #[test]
    fn frequent_orders_by_usage_and_recent_by_time() {
        let mut entries: Vec<_> = (0..12).map(|i| entry(i, 1, 1000 + i, -1)).collect();
        entries.push(entry(99, 20, 100, -1));

        sort_unpinned(&mut entries, JumpListCategoryKind::Frequent);
        assert_eq!(entries[0].entry_id, 99);

        sort_unpinned(&mut entries, JumpListCategoryKind::Recent);
        assert_eq!(entries[0].entry_id, 11);
        assert_eq!(entries.last().unwrap().entry_id, 99);
    }
}
