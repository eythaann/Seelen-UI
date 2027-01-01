use windows::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{
        EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED, FindWindowExA, SW_HIDE,
        WINDOW_EX_STYLE, WS_EX_LAYERED, WS_EX_TRANSPARENT,
    },
};

use crate::{
    error::Result, pcstr, platform::window::Window, widgets::weg::SeelenWeg,
    windows_api::WindowsApi,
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

                if class.eq("XamlExplorerHostIslandWindow")
                    && origin.title().is_empty()
                    && !is_click_through_overlay(WindowsApi::get_ex_styles(origin_hwnd))
                {
                    let content_hwnd = unsafe {
                        FindWindowExA(
                            Some(origin_hwnd),
                            None,
                            pcstr!("Windows.UI.Composition.DesktopWindowContentBridge"),
                            None,
                        )
                        .unwrap_or_default()
                    };

                    if !content_hwnd.is_invalid() {
                        let input_hwnd = unsafe {
                            FindWindowExA(
                                Some(content_hwnd),
                                None,
                                pcstr!("Windows.UI.Input.InputSite.WindowClass"),
                                None,
                            )
                            .unwrap_or_default()
                        };
                        if !input_hwnd.is_invalid() {
                            // can fail on volume window island
                            let _ = WindowsApi::show_window_async(input_hwnd, SW_HIDE);
                        }
                        // can fail on volume window island
                        let _ = WindowsApi::show_window_async(content_hwnd, SW_HIDE);
                        WindowsApi::show_window_async(origin_hwnd, SW_HIDE)?;
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// Explorer also hosts click-through overlays in untitled `XamlExplorerHostIslandWindow`s, like
/// the Snap Layouts bar shown when a window is dragged to the top of the screen. Unlike the native
/// flyouts replaced by Seelen (volume, brightness, media), these overlays never take input, so they
/// are created as layered click-through windows (`WS_EX_LAYERED | WS_EX_TRANSPARENT`), styles that
/// are already set on `EVENT_OBJECT_CREATE`. Hiding them breaks the feature: explorer keeps the bar
/// working (the snap preview still appears) but it is never drawn again.
fn is_click_through_overlay(ex_style: WINDOW_EX_STYLE) -> bool {
    ex_style.contains(WS_EX_LAYERED | WS_EX_TRANSPARENT)
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE;

    use super::is_click_through_overlay;

    #[test]
    fn snap_layouts_bar_is_not_hidden() {
        // ex style observed on the Snap Layouts bar host (layered + transparent + tool window + topmost)
        assert!(is_click_through_overlay(WINDOW_EX_STYLE(0x002800A8)));
    }

    #[test]
    fn volume_flyout_is_still_hidden() {
        // ex style observed on the volume flyout host (no activate + tool window + topmost)
        assert!(!is_click_through_overlay(WINDOW_EX_STYLE(0x08200088)));
    }

    #[test]
    fn transparent_alone_is_not_enough() {
        // WS_EX_TRANSPARENT without WS_EX_LAYERED is not the overlay pattern
        assert!(!is_click_through_overlay(WINDOW_EX_STYLE(0x08200088 | 0x20)));
        // nor WS_EX_LAYERED alone
        assert!(!is_click_through_overlay(WINDOW_EX_STYLE(0x08200088 | 0x80000)));
    }
}
