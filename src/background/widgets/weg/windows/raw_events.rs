use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, SW_HIDE,
    },
};

use crate::{
    error::Result, platform::window::Window, widgets::weg::SeelenWeg, windows_api::WindowsApi,
};

static TASKBAR_CLASS: [&str; 2] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

impl SeelenWeg {
    // move this to independent function as this should work independently if dock is enabled or not
    pub fn process_raw_win_event(event: u32, origin_hwnd: HWND) -> Result<()> {
        let origin = Window::from(origin_hwnd);
        match event {
            EVENT_OBJECT_UNCLOAKED => {
                let class = origin.class();
                // this will hide native notification center and notifications preview
                if class == "Windows.UI.Core.CoreWindow"
                    && origin
                        .exe_path()
                        .is_ok_and(|path| path.ends_with("ShellExperienceHost.exe"))
                {
                    let _ = WindowsApi::show_window_async(origin_hwnd, SW_HIDE);
                    return Ok(());
                }
            }
            EVENT_OBJECT_SHOW | EVENT_OBJECT_CREATE => {
                let class = origin.class();
                // Only the taskbar window itself: its child windows show and hide as part of
                // the taskbar's own layout, and each of them would request another hide.
                // Wait for the show event too: on create, explorer is still setting the
                // taskbar up, and changing its app bar state then can crash explorer.
                if TASKBAR_CLASS.contains(&class.as_str()) {
                    if event == EVENT_OBJECT_SHOW {
                        Self::hide_native_taskbar();
                    }
                    return Ok(());
                }

                // Shell XAML island hosts (e.g. the Win+X Quick Link menu) share the same
                // `XamlExplorerHostIslandWindow` structure as the volume/brightness flyout and
                // cannot be reliably distinguished at the window level. Hiding them here also
                // hid the Win+X menu, breaking the shortcut (see #2109), so this branch was
                // removed; the Dock provides its own volume flyout instead.
            }
            _ => {}
        }
        Ok(())
    }
}
