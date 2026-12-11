//! Windows Jump List AppID derivation and candidate resolution.

use std::path::{Path, PathBuf};

use windows::{
    Win32::UI::Shell::{
        FOLDERID_LocalAppData, FOLDERID_ProgramFilesX64, FOLDERID_ProgramFilesX86,
        FOLDERID_RoamingAppData, FOLDERID_System, FOLDERID_Windows,
    },
    core::GUID,
};

use crate::{system_modules::start::StartMenuManager, windows_api::WindowsApi};

/// ECMA-182 polynomial (reflected) used by the shell to hash AppIDs.
const CRC64_POLY: u64 = 0x92C6_4265_D321_39A4;
/// Explicit AppID Explorer sets on its windows (and its `File Explorer` shortcut, which points to a
/// shell namespace, not to the exe), so it can't be derived from `explorer.exe`.
const EXPLORER_APP_ID: &str = "Microsoft.Windows.Explorer";
const EXPLORER_EXE: &str = "explorer.exe";

/// Folders the shell replaces by `{FOLDERID}` when deriving an AppID from an exe path.
const KNOWN_FOLDERS: &[GUID] = &[
    FOLDERID_System,
    FOLDERID_ProgramFilesX86,
    FOLDERID_ProgramFilesX64,
    FOLDERID_Windows,
    FOLDERID_LocalAppData,
    FOLDERID_RoamingAppData,
];

/// Computes the 16-char lowercase hex hash Windows uses for `.automaticDestinations-ms`
/// and `.customDestinations-ms` filenames.
pub fn crc64_app_id(input: &str) -> String {
    const TABLE: [u64; 256] = build_crc64_table();

    let mut crc = u64::MAX;
    for ch in input.chars() {
        for upper in ch.to_uppercase() {
            for unit in upper.encode_utf16(&mut [0u16; 2]) {
                for byte in unit.to_le_bytes() {
                    let idx = ((crc ^ byte as u64) & 0xFF) as usize;
                    crc = TABLE[idx] ^ (crc >> 8);
                }
            }
        }
    }
    format!("{crc:016x}")
}

/// Returns ordered, deduplicated AppID candidates that Windows may store Jump Lists under.
pub fn candidate_app_ids(path: Option<&Path>, umid: Option<&str>) -> Vec<String> {
    let mut candidates = Vec::new();

    if let Some(umid) = umid {
        push_unique(&mut candidates, umid.to_owned());
    }

    let Some(path) = path.filter(|p| !p.as_os_str().is_empty()) else {
        return candidates;
    };

    if path.exists()
        && let Ok(file_umid) = WindowsApi::get_file_umid(path)
    {
        push_unique(&mut candidates, file_umid);
    }

    let mut exe_paths: Vec<PathBuf> = Vec::new();
    let is_lnk = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"));
    if is_lnk
        && let Ok((target, _, _)) = WindowsApi::resolve_lnk_target(path)
        && !target.as_os_str().is_empty()
    {
        if target.exists()
            && let Ok(target_umid) = WindowsApi::get_file_umid(&target)
        {
            push_unique(&mut candidates, target_umid);
        }
        exe_paths.push(target);
    }
    exe_paths.push(path.to_path_buf());

    for exe in &exe_paths {
        if is_system_explorer(exe) {
            push_unique(&mut candidates, EXPLORER_APP_ID.to_owned());
        }
        if let Some(item) = StartMenuManager::instance().get_by_target(exe)
            && let Some(start_umid) = &item.umid
        {
            push_unique(&mut candidates, start_umid.clone());
        }
        if let Some(known_path) = known_folder_app_id(exe) {
            push_unique(&mut candidates, known_path);
        }
        push_unique(&mut candidates, exe.to_string_lossy().replace('/', "\\"));
    }

    candidates
}

const fn build_crc64_table() -> [u64; 256] {
    let mut table = [0u64; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut crc = i as u64;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ CRC64_POLY
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
}

fn known_folder_app_id(path: &Path) -> Option<String> {
    let normalized = path.to_string_lossy().replace('/', "\\");
    for folder_id in KNOWN_FOLDERS {
        let Ok(folder) = WindowsApi::known_folder(*folder_id) else {
            continue;
        };
        let base = folder.to_string_lossy().replace('/', "\\");
        if let Some(rel) = strip_prefix_ignore_case(&normalized, &base) {
            // `GUID`'s Debug is the registry format without braces: `XXXXXXXX-XXXX-...`
            return Some(format!("{{{folder_id:?}}}\\{rel}"));
        }
    }
    None
}

fn is_system_explorer(path: &Path) -> bool {
    WindowsApi::known_folder(FOLDERID_Windows)
        .is_ok_and(|windows| is_same_path(path, &windows.join(EXPLORER_EXE)))
}

fn is_same_path(a: &Path, b: &Path) -> bool {
    let normalize = |p: &Path| p.to_string_lossy().replace('/', "\\");
    normalize(a).eq_ignore_ascii_case(&normalize(b))
}

fn strip_prefix_ignore_case<'a>(full: &'a str, base: &str) -> Option<&'a str> {
    let base = base.trim_end_matches(['\\', '/']);
    if full.len() <= base.len() || !full.is_char_boundary(base.len()) {
        return None;
    }
    let (prefix, rest) = full.split_at(base.len());
    if !prefix.eq_ignore_ascii_case(base) {
        return None;
    }
    rest.strip_prefix('\\').or_else(|| rest.strip_prefix('/'))
}

fn push_unique(out: &mut Vec<String>, candidate: String) {
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return;
    }
    if !out
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(trimmed))
    {
        out.push(trimmed.to_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::{KNOWN_FOLDERS, crc64_app_id, strip_prefix_ignore_case};

    /// The `{FOLDERID}` prefixes the shell writes in AppIDs (Program Files is the X64 one).
    #[test]
    fn known_folders_format_like_the_shell_app_id() {
        let formatted: Vec<_> = KNOWN_FOLDERS.iter().map(|id| format!("{id:?}")).collect();
        assert_eq!(
            formatted,
            [
                "1AC14E77-02E7-4E5D-B744-2EB1AE5198B7",
                "7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E",
                "6D809377-6AF0-444B-8957-A3773F02200E",
                "F38BF404-1D43-42F2-9305-67DE0B28FC23",
                "F1B32785-6FBA-4FCF-9D55-7B8E7F157091",
                "3EB685DB-65F9-4CF6-A03A-E3EF65729F3D",
            ]
        );
    }

    #[test]
    fn crc64_matches_known_windows_jump_list_ids() {
        assert_eq!(
            crc64_app_id("Chrome.N5C7MOECUVM7JDG5JTUISEZFAU"),
            "47a6df81237f19b1"
        );
        assert_eq!(
            crc64_app_id("Microsoft.Windows.Explorer"),
            "f01b4d95cf55d32a"
        );
        assert_eq!(
            crc64_app_id("Microsoft.VisualStudioCode"),
            "1ced32d74a95c7bc"
        );
    }

    #[test]
    fn crc64_is_case_insensitive() {
        assert_eq!(
            crc64_app_id("microsoft.windows.explorer"),
            crc64_app_id("MICROSOFT.WINDOWS.EXPLORER")
        );
    }

    #[test]
    fn strip_prefix_handles_case_and_multibyte_utf8() {
        assert_eq!(
            strip_prefix_ignore_case(r"C:\Program Files\Tencent\QQNT\QQ.exe", r"c:\program files"),
            Some(r"Tencent\QQNT\QQ.exe")
        );
        assert_eq!(
            strip_prefix_ignore_case(
                r"C:\Program Files (x86)\WXWork\WXWork.exe",
                r"C:\Program Files"
            ),
            None
        );
        assert_eq!(
            strip_prefix_ignore_case(r"C:\中文目录\app.exe", r"C:\Program Files"),
            None
        );
    }
}
