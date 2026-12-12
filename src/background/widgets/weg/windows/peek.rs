//! Window peek (Aero Peek): shows one window at full size and fades the rest of the desktop, the way
//! the native taskbar does when the cursor rests on a thumbnail.
//!
//! Uses the undocumented `DwmpActivateLivePreview` (dwmapi.dll ordinal 113), the entry point the
//! shell itself uses. It is resolved at runtime so a Windows build without it simply has no peek.

use std::{sync::LazyLock, time::Duration};

use windows::{
    Win32::{
        Foundation::{HWND, POINT},
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
        UI::WindowsAndMessaging::{
            GA_ROOT, GetAncestor, GetCursorPos, IsWindow, IsWindowVisible, WindowFromPoint,
        },
    },
    core::{BOOL, HRESULT, PCSTR, w},
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

use crate::{error::Result, utils::lock_free::TracedMutex};

/// `peek_type` value the shell uses for a taskbar thumbnail peek.
const PEEK_TYPE_TASKBAR: u32 = 1;

/// How often an active peek checks that its popup is still in use.
const WATCH_INTERVAL: Duration = Duration::from_millis(100);

/// Failed attempts to end a peek (one per [`WATCH_INTERVAL`]) before giving up on it.
const MAX_STOP_ATTEMPTS: u32 = 10;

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

/// Current peek, so it can always be ended.
static ACTIVE: TracedMutex<Option<Peek>> = TracedMutex::new(None);

#[derive(Clone, Copy)]
struct Peek {
    /// The thumbnail popup that started the peek.
    popup: isize,
    /// The window being peeked.
    target: isize,
}

type DwmpActivateLivePreview = unsafe extern "system" fn(
    peek_on: BOOL,
    peek: HWND,
    topmost: HWND,
    peek_type: u32,
    reserved: usize,
) -> HRESULT;

/// The Windows peek setting (`EnableAeroPeek`): off only when explicitly `0`.
fn peek_enabled(value: Option<u32>) -> bool {
    value != Some(0)
}

/// Safety net for when the popup can no longer end the peek itself (renderer crash, missed event):
/// a peek only makes sense while the cursor is on its visible popup and the window still exists.
fn peek_outlived(popup_visible: bool, cursor_on_popup: bool, target_alive: bool) -> bool {
    !(popup_visible && cursor_on_popup && target_alive)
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
    let watching = active.is_some();
    *active = Some(Peek {
        popup: topmost,
        target,
    });
    drop(active);
    if !watching {
        std::thread::spawn(watch_active_peek);
    }
    Ok(())
}

/// Runs while a peek is active and ends it once [`peek_outlived`] says so.
fn watch_active_peek() {
    let mut failed_stops = 0;
    loop {
        std::thread::sleep(WATCH_INTERVAL);
        let mut active = ACTIVE.lock();
        let Some(peek) = *active else {
            return;
        };
        // SAFETY: read-only queries on window handles, which may be stale (they then just fail).
        let (popup_visible, cursor_on_popup, target_alive) = unsafe {
            let popup = HWND(peek.popup as _);
            let mut cursor = POINT::default();
            let cursor_on_popup = GetCursorPos(&mut cursor).is_ok()
                && GetAncestor(WindowFromPoint(cursor), GA_ROOT) == popup;
            (
                IsWindowVisible(popup).as_bool(),
                cursor_on_popup,
                IsWindow(Some(HWND(peek.target as _))).as_bool(),
            )
        };
        if !peek_outlived(popup_visible, cursor_on_popup, target_alive) {
            failed_stops = 0;
            continue;
        }
        let Err(error) = stop(&mut active, || activate(false, 0, 0)) else {
            return;
        };
        failed_stops += 1;
        if failed_stops >= MAX_STOP_ATTEMPTS {
            log::error!("Could not end the window peek after {failed_stops} attempts: {error:?}");
            *active = None;
            return;
        }
    }
}

/// Ends the current peek, if any. On failure the peek stays recorded, so the watcher retries it.
pub fn end_peek() -> Result<()> {
    stop(&mut ACTIVE.lock(), || activate(false, 0, 0))
}

/// Forgets `active` only once `deactivate` (the DWM call) succeeded.
fn stop(active: &mut Option<Peek>, deactivate: impl FnOnce() -> Result<()>) -> Result<()> {
    if active.is_none() {
        return Ok(());
    }
    deactivate()?;
    *active = None;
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

    #[test]
    fn stopping_keeps_the_peek_until_dwm_ends_it() {
        let peek = Peek {
            popup: 1,
            target: 2,
        };
        let mut active = Some(peek);
        assert!(stop(&mut active, || Err("dwm failed".into())).is_err());
        assert!(active.is_some(), "kept so the stop can be retried");
        assert!(stop(&mut active, || Ok(())).is_ok());
        assert!(active.is_none());
    }

    #[test]
    fn stopping_without_a_peek_does_not_call_dwm() {
        let mut active = None;
        assert!(stop(&mut active, || panic!("must not be called")).is_ok());
    }

    #[test]
    fn peek_ends_when_its_popup_is_no_longer_in_use() {
        assert!(!peek_outlived(true, true, true));
        assert!(peek_outlived(false, true, true), "popup hidden");
        assert!(peek_outlived(true, false, true), "cursor left the popup");
        assert!(peek_outlived(true, true, false), "peeked window destroyed");
    }
}
