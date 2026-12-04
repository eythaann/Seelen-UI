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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DestListEntry {
    pub entry_id: u64,
    pub last_access_ft: u64,
    pub pin_status: i32,
    pub path: String,
}

impl DestListEntry {
    pub fn is_pinned(&self) -> bool {
        self.pin_status >= 0
    }
}

pub fn read_automatic_destinations(app_id: &str, path: &Path) -> Result<AutomaticJumpList> {
    if !path.is_file() {
        return Ok(AutomaticJumpList {
            pinned: None,
            recent: None,
        });
    }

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

        let mut recent_raw: Vec<DestListEntry> =
            entries.iter().filter(|e| !e.is_pinned()).cloned().collect();
        recent_raw.sort_by_key(|b| std::cmp::Reverse(b.last_access_ft));

        let mut pinned_items = Vec::new();
        for raw in pinned_raw {
            if pinned_items.len() >= MAX_PINNED_ITEMS {
                break;
            }
            if let Some(entry) = load_auto_entry(&storage, app_id, &raw) {
                pinned_items.push(entry);
            }
        }

        let mut recent_items = Vec::new();
        for raw in recent_raw {
            if recent_items.len() >= MAX_RECENT_ITEMS {
                break;
            }
            if let Some(entry) = load_auto_entry(&storage, app_id, &raw) {
                recent_items.push(entry);
            }
        }

        Ok(AutomaticJumpList {
            pinned: (!pinned_items.is_empty()).then_some(JumpListCategory {
                kind: JumpListCategoryKind::Pinned,
                title: None,
                items: pinned_items,
            }),
            recent: (!recent_items.is_empty()).then_some(JumpListCategory {
                kind: JumpListCategoryKind::Recent,
                title: None,
                items: recent_items,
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
        let last_access_ft = read_u64_le(bytes, offset + 100)?;
        let pin_status = read_i32_le(bytes, offset + 108)?;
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
            last_access_ft,
            pin_status,
            path,
        });
        offset = next_offset;
    }

    Ok(entries)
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

    fn push_entry(
        buf: &mut Vec<u8>,
        fixed_len: usize,
        entry_id: u64,
        last_access_ft: u64,
        pin_status: i32,
        path: &str,
        trailer_len: usize,
    ) {
        let start = buf.len();
        buf.resize(start + fixed_len, 0);
        buf[start + 88..start + 96].copy_from_slice(&entry_id.to_le_bytes());
        buf[start + 100..start + 108].copy_from_slice(&last_access_ft.to_le_bytes());
        buf[start + 108..start + 112].copy_from_slice(&pin_status.to_le_bytes());

        let units: Vec<u16> = path.encode_utf16().collect();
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

        push_entry(&mut buf, 128, 0x1a, 500, 0, r"C:\Work\Spec.docx", 4);
        push_entry(&mut buf, 128, 0x2b, 900, -1, r"C:\Code\main.rs", 4);

        let entries = parse_dest_list(&buf).unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].is_pinned());
        assert_eq!(entries[0].entry_id, 0x1a);
        assert_eq!(entries[0].path, r"C:\Work\Spec.docx");
        assert!(!entries[1].is_pinned());
        assert_eq!(entries[1].entry_id, 0x2b);
        assert_eq!(entries[1].path, r"C:\Code\main.rs");
    }

    #[test]
    fn parses_v1_dest_list_without_trailer() {
        let mut buf = vec![0u8; 32];
        buf[0..4].copy_from_slice(&1u32.to_le_bytes());
        buf[4..8].copy_from_slice(&1u32.to_le_bytes());

        push_entry(&mut buf, 112, 7, 42, -1, r"D:\Notes.txt", 0);

        let entries = parse_dest_list(&buf).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].entry_id, 7);
        assert_eq!(entries[0].path, r"D:\Notes.txt");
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
