use std::{
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use seelen_core::{Point, handlers::SeelenEvent};
use tauri::{Emitter, Listener};
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_MAXIMUMTOUCHES, SM_MOUSEPRESENT,
};

use crate::{
    app::{emit_to_webviews, get_app_handle},
    error::{Result, ResultLogExt},
    utils::spawn_named_thread,
    windows_api::input::Mouse,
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

fn is_touch_only(has_touch: bool, has_mouse: bool) -> bool {
    has_touch && !has_mouse
}

fn detect_touch_primary() -> bool {
    is_touch_only(has_touch_digitizer(), has_mouse_device())
}

pub fn start_tracking() {
    // Allow reloaded or newly mounted webviews to sync the live value after attaching their listener.
    let app = get_app_handle();
    app.listen(super::TOUCH_PRIMARY_REQUEST_EVENT, move |_event| {
        get_app_handle()
            .emit(super::TOUCH_PRIMARY_CHANGED_EVENT, is_touch_primary())
            .log_error();
    });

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

            let next = detect_touch_primary();
            if IS_TOUCH_PRIMARY.swap(next, Ordering::AcqRel) != next {
                get_app_handle()
                    .emit(super::TOUCH_PRIMARY_CHANGED_EVENT, next)
                    .log_error();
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
        assert!(!is_touch_only(false, true));
        assert!(!is_touch_only(false, false));
    }

    #[test]
    fn touchscreen_laptop_with_mouse_or_touchpad_is_not_touch_primary() {
        assert!(!is_touch_only(true, true));
    }

    #[test]
    fn touch_device_without_mouse_hardware_is_touch_primary() {
        assert!(is_touch_only(true, false));
    }
}
