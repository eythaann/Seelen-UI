//! Reads and mutates Windows `.automaticDestinations-ms` Jump Lists (Pinned and Recent entries).

use std::path::{Path, PathBuf};

use seelen_core::system_state::{
    JumpListCategory, JumpListCategoryKind, JumpListEntry, JumpListEntrySource,
};
use slu_utils::windows::{Com, WindowsString};
use windows::Win32::{
    System::Com::{
        IPersistStream, IStream, STGM_READ, STGM_SHARE_DENY_WRITE, STGM_SHARE_EXCLUSIVE,
        StructuredStorage::{IStorage, StgOpenStorage},
    },
    UI::Shell::{ApplicationDestinations, IApplicationDestinations, IShellLinkW, ShellLink},
};
use windows_core::{IUnknown, Interface};

use crate::error::Result;

use super::{extract_shell_link_entry, read_stream_bytes};

const MAX_PINNED_ITEMS: usize = 10;
const MAX_RECENT_ITEMS: usize = 10;
const DEST_LIST_HEADER_LEN: usize = 32;

pub struct AutomaticJumpList {
    pub pinned: Option<JumpListCategory>,
    pub recent: Option<JumpListCategory>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DestListEntry {
    pub entry_id: u64,
    /// Decayed usage score stored at offset 96 (`f32`) across DestList versions.
    pub access_score: f32,
    /// Interaction count stored at offset 116 (`u32`) in DestList v3+.
    pub access_count: u32,
    pub last_access_ft: u64,
    pub pin_status: i32,
    pub path: String,
}

impl DestListEntry {
    pub fn is_pinned(&self) -> bool {
        self.pin_status >= 0
    }
}

pub fn read_automatic_destinations(
    app_id: &str,
    path: &Path,
    known_kind: JumpListCategoryKind,
) -> Result<AutomaticJumpList> {
    if !path.is_file() {
        return Ok(AutomaticJumpList {
            pinned: None,
            recent: None,
        });
    }

    let auto_kind = match known_kind {
        JumpListCategoryKind::Frequent => JumpListCategoryKind::Frequent,
        _ => JumpListCategoryKind::Recent,
    };

    Com::run_with_context(|| {
        let storage = open_auto_storage(path)?;
        let dest_stream = unsafe {
            storage.OpenStream(
                WindowsString::from_str("DestList").as_pcwstr(),
                None,
                STGM_READ | STGM_SHARE_EXCLUSIVE,
                0,
            )?
        };
        let dest_bytes = read_stream_bytes(&dest_stream)?;
        let entries = parse_dest_list(&dest_bytes)?;

        let mut pinned_raw: Vec<DestListEntry> =
            entries.iter().filter(|e| e.is_pinned()).cloned().collect();
        pinned_raw.sort_by_key(|e| e.pin_status);

        let unpinned_raw = order_unpinned_entries(&entries, auto_kind);

        let mut pinned_items = Vec::new();
        for raw in pinned_raw {
            if pinned_items.len() >= MAX_PINNED_ITEMS {
                break;
            }
            if let Some(entry) = load_auto_entry(&storage, app_id, &raw) {
                pinned_items.push(entry);
            }
        }

        let mut unpinned_items = Vec::new();
        for raw in unpinned_raw {
            if unpinned_items.len() >= MAX_RECENT_ITEMS {
                break;
            }
            if let Some(entry) = load_auto_entry(&storage, app_id, &raw) {
                unpinned_items.push(entry);
            }
        }

        Ok(AutomaticJumpList {
            pinned: (!pinned_items.is_empty()).then_some(JumpListCategory {
                kind: JumpListCategoryKind::Pinned,
                title: None,
                items: pinned_items,
            }),
            recent: (!unpinned_items.is_empty()).then_some(JumpListCategory {
                kind: auto_kind,
                title: None,
                items: unpinned_items,
            }),
        })
    })
}

pub(crate) fn load_automatic_shell_link(path: &Path, stream_name: &str) -> Result<IShellLinkW> {
    let storage = open_auto_storage(path)?;
    open_stream_shell_link(&storage, stream_name)
}

pub fn remove_automatic_entry(
    auto_file: &Path,
    app_id: &str,
    stream_name: Option<&str>,
    entry_path: &str,
) -> Result<bool> {
    Com::run_with_context(|| {
        let dests: IApplicationDestinations = Com::create_instance(&ApplicationDestinations)?;
        let app_id_w = WindowsString::from_str(app_id);
        unsafe { dests.SetAppID(app_id_w.as_pcwstr())? };

        // Load the link into memory and release the storage lock before calling RemoveDestination,
        // which opens the `.automaticDestinations-ms` compound file for writing.
        if let Some(stream_name) = stream_name
            && auto_file.is_file()
            && let Ok(link) = load_automatic_shell_link(auto_file, stream_name)
            && let Ok(unk) = link.cast::<IUnknown>()
            && unsafe { dests.RemoveDestination(&unk) }.is_ok()
        {
            return Ok(true);
        }

        if !entry_path.is_empty() {
            let p = Path::new(entry_path);
            if p.exists()
                && let Ok(item) = crate::windows_api::WindowsApi::get_shell_item(p)
                && let Ok(unk) = item.cast::<IUnknown>()
                && unsafe { dests.RemoveDestination(&unk) }.is_ok()
            {
                return Ok(true);
            }
        }

        Ok(false)
    })
}

/// Parses a Windows `DestList` stream buffer without performing COM calls.
pub(crate) fn parse_dest_list(bytes: &[u8]) -> Result<Vec<DestListEntry>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if bytes.len() < DEST_LIST_HEADER_LEN {
        return Err("DestList header too short".into());
    }

    let version = read_u32_le(bytes, 0)?;
    let total_entries = read_u32_le(bytes, 4)? as usize;

    let (fixed_prefix_len, trailer_len) = match version {
        1 => (112usize, 0usize),
        v if v >= 3 => (128usize, 4usize),
        _ => return Err(format!("Unsupported DestList version: {version}").into()),
    };

    let mut entries = Vec::with_capacity(total_entries.min(256));
    let mut offset = DEST_LIST_HEADER_LEN;

    for _ in 0..total_entries {
        let Some(path_len_offset) = offset.checked_add(fixed_prefix_len) else {
            break;
        };
        let Some(path_start) = path_len_offset.checked_add(2) else {
            break;
        };
        if path_start > bytes.len() {
            break;
        }

        let entry_id = read_u64_le(bytes, offset + 88)?;
        let raw_score = read_f32_le(bytes, offset + 96)?;
        let access_score = if raw_score.is_finite() {
            raw_score
        } else {
            0.0
        };
        let last_access_ft = read_u64_le(bytes, offset + 100)?;
        let pin_status = read_i32_le(bytes, offset + 108)?;
        let access_count = if version >= 3 {
            read_u32_le(bytes, offset + 116)?
        } else {
            0
        };
        let path_chars = read_u16_le(bytes, path_len_offset)? as usize;

        let Some(path_byte_len) = path_chars.checked_mul(2) else {
            return Err("DestList path length overflow".into());
        };
        let Some(path_end) = path_start.checked_add(path_byte_len) else {
            return Err("DestList path offset overflow".into());
        };
        let Some(next_offset) = path_end.checked_add(trailer_len) else {
            return Err("DestList entry trailer overflow".into());
        };
        if next_offset > bytes.len() {
            return Err("Truncated DestList entry".into());
        }

        let path = decode_utf16_le(&bytes[path_start..path_end]);
        entries.push(DestListEntry {
            entry_id,
            access_score,
            access_count,
            last_access_ft,
            pin_status,
            path,
        });
        offset = next_offset;
    }

    Ok(entries)
}

/// Filters unpinned `DestList` entries and orders them for either `Frequent` or `Recent`.
pub(crate) fn order_unpinned_entries(
    entries: &[DestListEntry],
    kind: JumpListCategoryKind,
) -> Vec<DestListEntry> {
    let mut unpinned: Vec<DestListEntry> =
        entries.iter().filter(|e| !e.is_pinned()).cloned().collect();
    match kind {
        JumpListCategoryKind::Frequent => {
            unpinned.sort_by(|a, b| {
                b.access_count
                    .cmp(&a.access_count)
                    .then_with(|| b.access_score.total_cmp(&a.access_score))
                    .then_with(|| b.last_access_ft.cmp(&a.last_access_ft))
            });
        }
        _ => {
            unpinned.sort_by_key(|entry| std::cmp::Reverse(entry.last_access_ft));
        }
    }
    unpinned
}

fn open_auto_storage(path: &Path) -> Result<IStorage> {
    let wpath = WindowsString::from_os_string(path.as_os_str());
    Ok(unsafe {
        StgOpenStorage(
            wpath.as_pcwstr(),
            None,
            STGM_READ | STGM_SHARE_DENY_WRITE,
            None,
            0,
        )?
    })
}

fn open_stream_shell_link(storage: &IStorage, stream_name: &str) -> Result<IShellLinkW> {
    let wname = WindowsString::from_str(stream_name);
    let stream: IStream = unsafe {
        storage.OpenStream(wname.as_pcwstr(), None, STGM_READ | STGM_SHARE_EXCLUSIVE, 0)?
    };
    let link: IShellLinkW = Com::create_instance(&ShellLink)?;
    let persist: IPersistStream = link.cast()?;
    unsafe { persist.Load(&stream)? };
    Ok(link)
}

fn load_auto_entry(storage: &IStorage, app_id: &str, raw: &DestListEntry) -> Option<JumpListEntry> {
    let stream_name = format!("{:x}", raw.entry_id);
    let link = open_stream_shell_link(storage, &stream_name).ok()?;
    let fallback = (!raw.path.is_empty()).then_some(raw.path.as_str());
    let extracted = extract_shell_link_entry(&link, fallback)?;

    Some(JumpListEntry {
        id: format!("auto:{app_id}:{stream_name}"),
        title: extracted.title,
        description: extracted.description,
        target_path: extracted
            .target_path
            .or_else(|| fallback.map(str::to_owned)),
        arguments: extracted.arguments,
        working_dir: extracted.working_dir,
        icon_path: extracted.icon_path,
        removable: true,
        source: JumpListEntrySource::Automatic {
            app_id: app_id.to_owned(),
            stream_name: Some(stream_name),
            entry_path: raw.path.clone(),
        },
    })
}

pub fn auto_file_path(recent_dir: &Path, hash: &str) -> PathBuf {
    recent_dir
        .join("AutomaticDestinations")
        .join(format!("{hash}.automaticDestinations-ms"))
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or("DestList read out of bounds (u16)")?;
    Ok(u16::from_le_bytes(slice.try_into().unwrap()))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or("DestList read out of bounds (u32)")?;
    Ok(u32::from_le_bytes(slice.try_into().unwrap()))
}

fn read_i32_le(bytes: &[u8], offset: usize) -> Result<i32> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or("DestList read out of bounds (i32)")?;
    Ok(i32::from_le_bytes(slice.try_into().unwrap()))
}

fn read_f32_le(bytes: &[u8], offset: usize) -> Result<f32> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or("DestList read out of bounds (f32)")?;
    Ok(f32::from_le_bytes(slice.try_into().unwrap()))
}

fn read_u64_le(bytes: &[u8], offset: usize) -> Result<u64> {
    let slice = bytes
        .get(offset..offset + 8)
        .ok_or("DestList read out of bounds (u64)")?;
    Ok(u64::from_le_bytes(slice.try_into().unwrap()))
}

fn decode_utf16_le(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    String::from_utf16_lossy(&units)
        .trim_end_matches('\0')
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_entry(buf: &mut Vec<u8>, fixed_len: usize, trailer_len: usize, entry: &DestListEntry) {
        let start = buf.len();
        buf.resize(start + fixed_len, 0);
        buf[start + 88..start + 96].copy_from_slice(&entry.entry_id.to_le_bytes());
        buf[start + 96..start + 100].copy_from_slice(&entry.access_score.to_le_bytes());
        buf[start + 100..start + 108].copy_from_slice(&entry.last_access_ft.to_le_bytes());
        buf[start + 108..start + 112].copy_from_slice(&entry.pin_status.to_le_bytes());
        if fixed_len >= 120 {
            buf[start + 116..start + 120].copy_from_slice(&entry.access_count.to_le_bytes());
        }

        let units: Vec<u16> = entry.path.encode_utf16().collect();
        buf.extend_from_slice(&(units.len() as u16).to_le_bytes());
        for u in units {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        buf.resize(buf.len() + trailer_len, 0);
    }

    #[test]
    fn parses_v4_dest_list_pinned_and_recent() {
        let mut buf = vec![0u8; 32];
        buf[0..4].copy_from_slice(&4u32.to_le_bytes());
        buf[4..8].copy_from_slice(&2u32.to_le_bytes());
        buf[8..12].copy_from_slice(&1u32.to_le_bytes());

        push_entry(
            &mut buf,
            128,
            4,
            &DestListEntry {
                entry_id: 0x1a,
                access_score: 3.5,
                access_count: 12,
                last_access_ft: 500,
                pin_status: 0,
                path: r"C:\Work\Spec.docx".to_owned(),
            },
        );
        push_entry(
            &mut buf,
            128,
            4,
            &DestListEntry {
                entry_id: 0x2b,
                access_score: 1.0,
                access_count: 2,
                last_access_ft: 900,
                pin_status: -1,
                path: r"C:\Code\main.rs".to_owned(),
            },
        );

        let entries = parse_dest_list(&buf).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_pinned());
        assert_eq!(entries[0].entry_id, 0x1a);
        assert_eq!(entries[0].access_score, 3.5);
        assert_eq!(entries[0].access_count, 12);
        assert_eq!(entries[0].path, r"C:\Work\Spec.docx");
        assert!(!entries[1].is_pinned());
        assert_eq!(entries[1].entry_id, 0x2b);
        assert_eq!(entries[1].access_score, 1.0);
        assert_eq!(entries[1].access_count, 2);
        assert_eq!(entries[1].path, r"C:\Code\main.rs");
    }

    #[test]
    fn parses_v1_dest_list_without_trailer() {
        let mut buf = vec![0u8; 32];
        buf[0..4].copy_from_slice(&1u32.to_le_bytes());
        buf[4..8].copy_from_slice(&1u32.to_le_bytes());

        push_entry(
            &mut buf,
            112,
            0,
            &DestListEntry {
                entry_id: 7,
                access_score: 4.25,
                access_count: 0,
                last_access_ft: 42,
                pin_status: -1,
                path: r"D:\Notes.txt".to_owned(),
            },
        );

        let entries = parse_dest_list(&buf).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entry_id, 7);
        assert_eq!(entries[0].access_score, 4.25);
        assert_eq!(entries[0].access_count, 0);
        assert_eq!(entries[0].path, r"D:\Notes.txt");
    }

    #[test]
    fn frequent_orders_by_frequency_before_recent_cutoff() {
        let mut entries = Vec::new();
        // 12 one-off recent entries with newer timestamps (1000..1011).
        for i in 0..12u64 {
            entries.push(DestListEntry {
                entry_id: i,
                access_score: 1.0,
                access_count: 1,
                last_access_ft: 1000 + i,
                pin_status: -1,
                path: format!(r"C:\Recent\file_{i}.txt"),
            });
        }
        // Older entry with much higher usage frequency.
        entries.push(DestListEntry {
            entry_id: 99,
            access_score: 15.0,
            access_count: 20,
            last_access_ft: 100,
            pin_status: -1,
            path: r"C:\Work\daily.txt".to_owned(),
        });
        // Pinned entry must be excluded from unpinned lists.
        entries.push(DestListEntry {
            entry_id: 100,
            access_score: 99.0,
            access_count: 99,
            last_access_ft: 2000,
            pin_status: 0,
            path: r"C:\Work\pinned.txt".to_owned(),
        });

        let frequent = order_unpinned_entries(&entries, JumpListCategoryKind::Frequent);
        assert_eq!(frequent[0].entry_id, 99);
        assert!(frequent.iter().all(|e| e.entry_id != 100));

        let recent = order_unpinned_entries(&entries, JumpListCategoryKind::Recent);
        assert_eq!(recent[0].entry_id, 11);
        assert_eq!(recent.last().unwrap().entry_id, 99);
    }

    #[test]
    fn rejects_truncated_or_unsupported_dest_list() {
        assert_eq!(parse_dest_list(&[]).unwrap().len(), 0);
        assert!(parse_dest_list(&[1, 2, 3]).is_err());

        let mut bad_ver = vec![0u8; 32];
        bad_ver[0..4].copy_from_slice(&2u32.to_le_bytes());
        assert!(parse_dest_list(&bad_ver).is_err());

        let mut truncated = vec![0u8; 32];
        truncated[0..4].copy_from_slice(&4u32.to_le_bytes());
        truncated[4..8].copy_from_slice(&1u32.to_le_bytes());
        truncated.resize(32 + 128, 0);
        truncated.extend_from_slice(&20u16.to_le_bytes()); // claims 20 chars, none follow
        assert!(parse_dest_list(&truncated).is_err());
    }
}
