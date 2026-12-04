use std::path::{Path, PathBuf};

use crate::{
    error::Result,
    utils::constants::SEELEN_COMMON,
    windows_api::{WindowsApi, input::Keyboard, msix::MsixAppsManager},
};

/// `ShellExecute` inside explorer.exe, falling back to our own process.
pub fn execute(
    program: &str,
    args: Option<&str>,
    working_dir: Option<&Path>,
    elevated: bool,
) -> Result<()> {
    WindowsApi::execute(
        program.to_owned(),
        args.map(str::to_owned),
        working_dir.map(Path::to_path_buf),
        elevated,
    )
}

pub fn reveal(path: &Path) -> Result<()> {
    std::process::Command::new(SEELEN_COMMON.system_dir().join("explorer.exe"))
        .arg("/select,")
        .arg(path)
        .spawn()?;
    Ok(())
}

/// Only packaged (MSIX/AppX) apps are resolved, other AUMIDs fail.
pub fn app_executable(app_id: &str) -> Result<Option<PathBuf>> {
    MsixAppsManager::instance().get_app_path(app_id)
}

pub fn file_app_id(path: &Path) -> Result<String> {
    WindowsApi::get_file_umid(path)
}

pub fn file_display_name(path: &Path) -> Result<String> {
    WindowsApi::get_executable_display_name(path)
}

pub fn shortcut_target(path: &Path) -> Option<PathBuf> {
    if !is_lnk_path(path) {
        return None;
    }
    let (target_path, ..) = WindowsApi::resolve_lnk_target(path).ok()?;
    non_empty_shortcut_target(target_path)
}

/// There is no API to open it, pressing the Windows key is the only reliable trick.
pub fn open_native_start_menu() -> Result<()> {
    Keyboard::new().send_keys("{win}")
}

fn is_lnk_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
}

fn non_empty_shortcut_target(target_path: PathBuf) -> Option<PathBuf> {
    (!target_path.as_os_str().is_empty()).then_some(target_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_lnk_extensions_case_insensitively() {
        assert!(is_lnk_path(Path::new(r"C:\Apps\WeChat.lnk")));
        assert!(is_lnk_path(Path::new(r"C:\Apps\WeChat.LNK")));
        assert!(!is_lnk_path(Path::new(r"C:\Apps\WeChat.exe")));
        assert!(!is_lnk_path(Path::new(r"C:\Apps\WeChat")));
    }

    #[test]
    fn filters_empty_shortcut_targets() {
        assert_eq!(non_empty_shortcut_target(PathBuf::new()), None);
        assert_eq!(
            non_empty_shortcut_target(PathBuf::from(r"C:\Program Files\WeChat\WeChat.exe")),
            Some(PathBuf::from(r"C:\Program Files\WeChat\WeChat.exe"))
        );
    }
}
