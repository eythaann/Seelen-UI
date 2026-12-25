use ::windows::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE;

use crate::windows_api::event_window::{TASKBAR_CREATED, subscribe_to_background_window};

mod native_taskbar;
mod peek;
mod raw_events;
mod taskbar_guard;

pub use native_taskbar::get_windows_taskbar_pinned_apps as native_pinned_apps;
pub use peek::{end_peek, peek_window};
pub use taskbar_guard::{attach_taskbar_guard, detach_taskbar_guard};

/// Calls `on_change` when the native taskbars may have been recreated: explorer restarted
/// (`TaskbarCreated`) or the displays changed (`WM_DISPLAYCHANGE`).
pub fn on_native_taskbars_recreated<F>(on_change: F)
where
    F: Fn() + Send + Sync + 'static,
{
    let taskbar_created = *TASKBAR_CREATED;
    if taskbar_created == 0 {
        log::error!("Could not register TaskbarCreated for dock recovery");
    }
    subscribe_to_background_window(move |msg, _, _| {
        if msg == WM_DISPLAYCHANGE || (taskbar_created != 0 && msg == taskbar_created) {
            on_change();
        }
        Ok(())
    });
}
