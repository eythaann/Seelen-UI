use windows::Win32::UI::WindowsAndMessaging::WM_DISPLAYCHANGE;

use crate::{
    error::Result,
    state::FULL_STATE,
    widgets::weg::SeelenWeg,
    windows_api::event_window::{
        TASKBAR_CREATED, create_background_window, subscribe_to_background_window,
    },
};

/// The hidden window receiving the `WM_*` broadcasts (power, devices, session, ...).
pub fn start() -> Result<()> {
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
    create_background_window()
}
