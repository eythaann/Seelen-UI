use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};

use seelen_core::system_state::{Relaunch, RelaunchArguments};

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

pub fn shortcut_relaunch(path: &Path) -> Option<Relaunch> {
    if !is_lnk_path(path) {
        return None;
    }
    let (target_path, arguments, working_dir) = WindowsApi::resolve_lnk_target(path).ok()?;
    relaunch_from_shortcut_parts(target_path, &arguments, working_dir)
}

/// There is no API to open it, pressing the Windows key is the only reliable trick.
pub fn open_native_start_menu() -> Result<()> {
    Keyboard::new().send_keys("{win}")
}

fn is_lnk_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
}

fn relaunch_from_shortcut_parts(
    target_path: PathBuf,
    arguments: &OsStr,
    working_dir: PathBuf,
) -> Option<Relaunch> {
    if target_path.as_os_str().is_empty() {
        return None;
    }

    let args = if arguments.is_empty() {
        None
    } else {
        Some(RelaunchArguments::String(
            arguments.to_string_lossy().to_string(),
        ))
    };

    let working_dir = if !working_dir.as_os_str().is_empty() {
        Some(working_dir)
    } else {
        target_path.parent().map(Path::to_path_buf)
    };

    Some(Relaunch {
        command: target_path.to_string_lossy().to_string(),
        args,
        working_dir,
        icon: None,
    })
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
    fn builds_relaunch_from_shortcut_parts() {
        assert!(
            relaunch_from_shortcut_parts(PathBuf::new(), OsStr::new(""), PathBuf::new()).is_none()
        );

        let relaunch = relaunch_from_shortcut_parts(
            PathBuf::from(r"C:\Program Files\WeChat\WeChat.exe"),
            OsStr::new("--minimized"),
            PathBuf::new(),
        )
        .expect("non-empty target should produce relaunch");
        assert_eq!(relaunch.command, r"C:\Program Files\WeChat\WeChat.exe");
        assert!(matches!(
            relaunch.args,
            Some(RelaunchArguments::String(ref args)) if args == "--minimized"
        ));
        assert_eq!(
            relaunch.working_dir,
            Some(PathBuf::from(r"C:\Program Files\WeChat"))
        );
        assert_eq!(relaunch.icon, None);

        let with_dir = relaunch_from_shortcut_parts(
            PathBuf::from(r"C:\Apps\Tool.exe"),
            OsStr::new(""),
            PathBuf::from(r"D:\Work"),
        )
        .expect("non-empty target should produce relaunch");
        assert!(with_dir.args.is_none());
        assert_eq!(with_dir.working_dir, Some(PathBuf::from(r"D:\Work")));
    }
}
