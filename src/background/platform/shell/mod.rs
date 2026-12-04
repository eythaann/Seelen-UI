//! OS shell integration: launching programs, documents and URLs and installed apps.

#[cfg(windows)]
mod windows;

#[cfg(windows)]
use self::windows as imp;

use std::path::{Path, PathBuf};

use seelen_core::system_state::Relaunch;

use crate::error::Result;

/// Launches a program, document or URL with the OS shell, detached from our process (it doesn't
/// inherit our console, environment nor elevation).
pub fn execute(
    program: &str,
    args: Option<&str>,
    working_dir: Option<&Path>,
    elevated: bool,
) -> Result<()> {
    imp::execute(program, args, working_dir, elevated)
}

/// Opens a file or URL with its default handler.
pub fn open(target: &str) -> Result<()> {
    execute(target, None, None, false)
}

/// Shows the file selected in the OS file manager.
pub fn reveal(path: &Path) -> Result<()> {
    imp::reveal(path)
}

/// Executable of an installed app identified by its OS app id (the `umid` of the weg items).
/// `None` when the app is known but has no executable of its own.
pub fn app_executable(app_id: &str) -> Result<Option<PathBuf>> {
    imp::app_executable(app_id)
}

/// OS app id assigned to a file (Windows: the AUMID of a shortcut's property store).
pub fn file_app_id(path: &Path) -> Result<String> {
    imp::file_app_id(path)
}

/// Human readable name of a program or shortcut, as shown by the OS file manager.
pub fn file_display_name(path: &Path) -> Result<String> {
    imp::file_display_name(path)
}

/// Target launch info of a shortcut file (Windows: `.lnk`), or `None` if `path` is not a
/// shortcut or has no file target (e.g. packaged apps or shell namespace links).
pub fn shortcut_relaunch(path: &Path) -> Option<Relaunch> {
    imp::shortcut_relaunch(path)
}

/// Opens the start menu of the OS shell.
pub fn open_native_start_menu() -> Result<()> {
    imp::open_native_start_menu()
}
