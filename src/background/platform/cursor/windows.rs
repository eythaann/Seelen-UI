use std::{
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use seelen_core::{Point, handlers::SeelenEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSOR_SUPPRESSED, CURSORINFO, GetCursorInfo, GetSystemMetrics,
    SM_MAXIMUMTOUCHES, SM_MOUSEPRESENT,
};

use crate::{
    app::emit_to_webviews, error::Result, utils::spawn_named_thread, windows_api::input::Mouse,
};

static IS_TOUCH_PRIMARY: LazyLock<AtomicBool> =
    LazyLock::new(|| AtomicBool::new(detect_touch_primary()));

pub fn position() -> Result<Point> {
    Mouse::get_cursor_pos()
}

pub fn is_touch_primary() -> bool {
    IS_TOUCH_PRIMARY.load(Ordering::Acquire)
}

fn has_touch_digitizer() -> bool {
    unsafe { GetSystemMetrics(SM_MAXIMUMTOUCHES) > 0 }
}

fn has_mouse_device() -> bool {
    unsafe { GetSystemMetrics(SM_MOUSEPRESENT) != 0 }
}

/// Returns `(cursor_showing, cursor_suppressed)` from `GetCursorInfo`, or `(false, false)` on error.
fn cursor_visibility() -> (bool, bool) {
    let mut info = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetCursorInfo(&mut info) }.is_ok() {
        return (
            (info.flags & CURSOR_SHOWING) == CURSOR_SHOWING,
            (info.flags & CURSOR_SUPPRESSED) == CURSOR_SUPPRESSED,
        );
    }
    (false, false)
}

/// Determines whether touch should be treated as primary.
///
/// - `current == None` (startup): on touch-capable devices, a missing mouse or a suppressed
///   cursor means touch mode (preserving tablets even when `SM_MOUSEPRESENT` is nonzero due to
///   a virtual mouse port), while a visible cursor means mouse/touchpad mode (fixing touchscreen
///   laptops whose firmware leaves `ConvertibleSlateMode` at `0`).
/// - `current == Some(prev)` (runtime): a visible cursor exits touch mode immediately; a missing
///   mouse enters touch mode immediately; `CURSOR_SUPPRESSED` alone keeps `prev` so a single
///   finger tap on a touchscreen laptop never disables auto-hide or resizes maximized windows.
fn next_touch_primary(
    current: Option<bool>,
    has_touch: bool,
    has_mouse: bool,
    cursor_showing: bool,
    cursor_suppressed: bool,
) -> bool {
    if !has_touch {
        return false;
    }
    if !has_mouse {
        return true;
    }
    if cursor_showing {
        return false;
    }
    match current {
        None => cursor_suppressed,
        Some(prev) => prev,
    }
}

fn detect_touch_primary() -> bool {
    let (showing, suppressed) = cursor_visibility();
    next_touch_primary(None, has_touch_digitizer(), has_mouse_device(), showing, suppressed)
}

pub fn start_tracking() {
    spawn_named_thread("MouseEventHook", || {
        let mut last_pos = Point::default();
        let sleep_time = Duration::from_millis(100); // 10fps
        loop {
            // Pause when session is not interactive to reduce CPU usage
            if !crate::platform::session::is_interactive() {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }

            if let Ok(pos) = position()
                && last_pos != pos
            {
                emit_to_webviews(SeelenEvent::GlobalMouseMove, [pos.x, pos.y]);
                last_pos = pos;
            }

            let prev = is_touch_primary();
            let (showing, suppressed) = cursor_visibility();
            let next = next_touch_primary(
                Some(prev),
                has_touch_digitizer(),
                has_mouse_device(),
                showing,
                suppressed,
            );
            if IS_TOUCH_PRIMARY.swap(next, Ordering::AcqRel) != next {
                emit_to_webviews(SeelenEvent::TouchPrimaryChanged, next);
            }

            std::thread::sleep(sleep_time);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_touch_device_is_never_touch_primary() {
        assert!(!next_touch_primary(None, false, true, false, true));
        assert!(!next_touch_primary(Some(true), false, false, false, true));
    }

    #[test]
    fn touchscreen_laptop_with_visible_cursor_is_not_touch_primary() {
        assert!(!next_touch_primary(None, true, true, true, false));
        assert!(!next_touch_primary(Some(false), true, true, true, false));
    }

    #[test]
    fn tablet_with_virtual_mouse_port_keeps_touch_mode_at_startup() {
        assert!(next_touch_primary(None, true, true, false, true));
        assert!(next_touch_primary(Some(true), true, true, false, true));
    }

    #[test]
    fn single_tap_on_laptop_never_disables_auto_hide() {
        assert!(!next_touch_primary(Some(false), true, true, false, true));
    }

    #[test]
    fn moving_mouse_on_tablet_exits_touch_mode_immediately() {
        assert!(!next_touch_primary(Some(true), true, true, true, false));
    }

    #[test]
    fn touch_device_without_mouse_hardware_is_touch_primary() {
        assert!(next_touch_primary(None, true, false, false, false));
        assert!(next_touch_primary(Some(false), true, false, false, false));
    }
}
