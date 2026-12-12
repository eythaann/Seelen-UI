//! Window peek (Aero Peek): shows one window at full size and fades the rest of the desktop, the way
//! the native taskbar does when the cursor rests on a thumbnail.
//!
//! Uses the undocumented `DwmpActivateLivePreview` (dwmapi.dll ordinal 113), the entry point the
//! shell itself uses. It is resolved at runtime so a Windows build without it simply has no peek.

use std::sync::LazyLock;

use windows::{
    Win32::{
        Foundation::HWND,
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    },
    core::{BOOL, HRESULT, PCSTR, w},
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

use crate::{error::Result, utils::lock_free::TracedMutex};

/// `peek_type` value the shell uses for a taskbar thumbnail peek.
const PEEK_TYPE_TASKBAR: u32 = 1;

type DwmpActivateLivePreview = unsafe extern "system" fn(
    peek_on: BOOL,
    peek: HWND,
    topmost: HWND,
    peek_type: u32,
    reserved: usize,
) -> HRESULT;

static ACTIVATE_LIVE_PREVIEW: LazyLock<Option<DwmpActivateLivePreview>> = LazyLock::new(|| {
    // SAFETY: dwmapi stays loaded for the life of the process; ordinal 113 has the signature above.
    unsafe {
        let module = LoadLibraryW(w!("dwmapi.dll")).ok()?;
        let proc = GetProcAddress(module, PCSTR(113 as *const u8))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            DwmpActivateLivePreview,
        >(proc))
    }
});

/// Window currently peeked, so the peek can always be ended.
static ACTIVE: TracedMutex<Option<isize>> = TracedMutex::new(None);

/// The Windows peek setting (`EnableAeroPeek`): off only when explicitly `0`.
fn peek_enabled(value: Option<u32>) -> bool {
    value != Some(0)
}

fn read_peek_setting() -> Option<u32> {
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Microsoft\\Windows\\DWM")
        .and_then(|key| key.get_value::<u32, _>("EnableAeroPeek"))
        .ok()
}

fn activate(on: bool, peek: isize, topmost: isize) -> Result<()> {
    let Some(activate) = *ACTIVATE_LIVE_PREVIEW else {
        log::debug!("DwmpActivateLivePreview is not available, window peek disabled");
        return Ok(());
    };
    // SAFETY: plain call into dwmapi with window handles (DWM validates them).
    unsafe {
        activate(
            on.into(),
            HWND(peek as _),
            HWND(topmost as _),
            PEEK_TYPE_TASKBAR,
            0,
        )
    }
    .ok()?;
    Ok(())
}

/// Peeks `target`, keeping `topmost` (the thumbnail popup) visible above the peek.
pub fn peek_window(topmost: isize, target: isize) -> Result<()> {
    if !peek_enabled(read_peek_setting()) {
        return Ok(());
    }
    let mut active = ACTIVE.lock();
    activate(true, target, topmost)?;
    *active = Some(target);
    Ok(())
}

/// Ends the current peek, if any.
pub fn end_peek() -> Result<()> {
    let mut active = ACTIVE.lock();
    if active.take().is_some() {
        activate(false, 0, 0)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peek_setting_defaults_on() {
        assert!(peek_enabled(None));
        assert!(peek_enabled(Some(1)));
        assert!(!peek_enabled(Some(0)));
    }
}
