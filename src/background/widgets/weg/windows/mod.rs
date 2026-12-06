use crate::{
    state::FULL_STATE,
    widgets::weg::SeelenWeg,
    windows_api::event_window::{TASKBAR_CREATED, subscribe_to_background_window},
};
use ::windows::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE;

mod native_taskbar;
mod raw_events;
mod taskbar_guard;

pub use native_taskbar::get_windows_taskbar_pinned_apps as native_pinned_apps;
pub use taskbar_guard::{attach_taskbar_guard, detach_taskbar_guard};

pub fn listen_for_taskbar_changes() {
    let taskbar_created = *TASKBAR_CREATED;
    if taskbar_created == 0 {
        log::error!("Could not register TaskbarCreated for dock recovery");
    }
    subscribe_to_background_window(move |msg, _, _| {
        // Explorer can create an already-visible taskbar without a later window-show event.
        if (msg == WM_DISPLAYCHANGE || (taskbar_created != 0 && msg == taskbar_created))
            && FULL_STATE.load().is_weg_enabled()
        {
            SeelenWeg::hide_native_taskbar();
        }
        Ok(())
    });
}
