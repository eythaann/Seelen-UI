use slu_utils::windows::WindowEnumerator;
mod interactable;
mod snapshot;

pub(super) use interactable::is_interactable_window;

use std::{
    fmt::{Debug, Display},
    path::PathBuf,
    sync::LazyLock,
};

use seelen_core::{
    rect::Rect,
    system_state::{Relaunch, WindowHandle, ZOrder},
};
use slu_ipc::messages::SvcAction;
use windows::{
    ApplicationModel::AppInfo,
    Win32::{
        Foundation::{HWND, RECT},
        UI::{
            Shell::FOLDERID_System,
            WindowsAndMessaging::{
                GetWindowPlacement, HWND_BOTTOM, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST,
                SET_WINDOW_POS_FLAGS, SHOW_WINDOW_CMD, SW_FORCEMINIMIZE, SW_HIDE, SW_MAXIMIZE,
                SW_MINIMIZE, SW_NORMAL, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, WINDOWPLACEMENT,
                WINDOWPLACEMENT_FLAGS, WM_CLOSE, WPF_RESTORETOMAXIMIZED, WS_EX_TOPMOST, WS_SIZEBOX,
            },
        },
    },
};

use crate::{
    cli::ServicePipe,
    error::Result,
    platform::{
        hook::{HookManager, WindowEvent},
        monitor::Monitor,
        process::{Process, WindowsProcessExt},
    },
    system_modules::start::StartMenuManager,
    windows_api::{WindowsApi, types::AppUserModelId},
};

use super::{Window, WindowState};

/// Taskbar stand-in that UAC creates instead of the prompt when the requesting app is in the
/// background, the prompt is shown once the stand-in is activated (#1980).
const UAC_PROMPT_CLASS: &str = "$$$Secure UAP Dummy Window Class For Interim Dialog";

static SYSTEM_DIR: LazyLock<PathBuf> = LazyLock::new(|| {
    WindowsApi::known_folder(FOLDERID_System).expect("Failed to get system folder")
});
static APP_FRAME_HOST_PATH: LazyLock<PathBuf> =
    LazyLock::new(|| SYSTEM_DIR.join("ApplicationFrameHost.exe"));
static CONSENT_PATH: LazyLock<PathBuf> = LazyLock::new(|| SYSTEM_DIR.join("consent.exe"));

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct NativeWindow(HWND);

unsafe impl Send for NativeWindow {}
unsafe impl Sync for NativeWindow {}

impl NativeWindow {
    pub fn get_foregrounded() -> Self {
        Self(WindowsApi::get_foreground_window())
    }

    pub fn enumerate() -> Result<Vec<Self>> {
        Ok(WindowEnumerator::new().map(Self)?)
    }

    pub fn handle(&self) -> WindowHandle {
        self.0.0 as WindowHandle
    }

    pub fn is_electron(&self) -> bool {
        self.class() == "Chrome_WidgetWin_1"
    }

    pub fn title(&self) -> String {
        WindowsApi::get_window_text(self.0)
    }

    pub fn class(&self) -> String {
        WindowsApi::get_class(self.0).unwrap_or_default()
    }

    pub fn process_id(&self) -> u32 {
        WindowsApi::window_thread_process_id(self.0).0
    }

    pub fn app_display_name(&self) -> Result<String> {
        if let Some(umid) = self.app_user_model_id() {
            match umid {
                AppUserModelId::Appx(umid) => {
                    let info = AppInfo::GetFromAppUserModelId(&umid.into())?;
                    return Ok(info.DisplayInfo()?.DisplayName()?.to_string_lossy());
                }
                AppUserModelId::PropertyStore(ref umid) => {
                    if let Some(display_name) = self.relaunch_display_name() {
                        return Ok(display_name);
                    }
                    let guard = StartMenuManager::instance();
                    if let Some(item) = guard.get_by_file_umid(umid) {
                        return Ok(item.display_name.clone());
                    }
                }
            }
        }
        self.process().display_name()
    }

    pub fn outer_rect(&self) -> Result<Rect> {
        Ok(from_win32_rect(WindowsApi::get_outer_window_rect(self.0)?))
    }

    pub fn inner_rect(&self) -> Result<Rect> {
        Ok(from_win32_rect(WindowsApi::get_inner_window_rect(self.0)?))
    }

    pub fn parent(&self) -> Option<Self> {
        WindowsApi::get_parent(self.0).ok().map(Self)
    }

    pub fn owner(&self) -> Option<Self> {
        WindowsApi::get_owner(self.0).ok().map(Self)
    }

    pub fn children(&self) -> Result<Vec<Self>> {
        Ok(WindowEnumerator::new().with_parent(self.0).map(Self)?)
    }

    pub fn monitor(&self) -> Monitor {
        Monitor::from(WindowsApi::monitor_from_window(self.0))
    }

    pub fn is_window(&self) -> bool {
        WindowsApi::is_window(self.0)
    }

    pub fn is_visible(&self) -> bool {
        WindowsApi::is_window_visible(self.0)
    }

    pub fn is_minimized(&self) -> bool {
        WindowsApi::is_iconic(self.0)
    }

    pub fn is_maximized(&self) -> bool {
        WindowsApi::is_zoomed(self.0)
    }

    pub fn is_cloaked(&self) -> bool {
        WindowsApi::is_cloaked(self.0).unwrap_or(false)
    }

    pub fn is_focused(&self) -> bool {
        WindowsApi::get_foreground_window() == self.0
    }

    pub fn is_fullscreen(&self) -> bool {
        WindowsApi::is_fullscreen(self.0).unwrap_or(false)
            && !self.is_desktop()
            && !self.process().is_seelen() // we ignore seelen widgets
    }

    /// this means all windows that are part of the UI desktop not the real desktop window
    pub fn is_desktop(&self) -> bool {
        WindowsApi::get_desktop_window() == self.0 || {
            let class = self.class();
            class == "Progman" || {
                class == "WorkerW"
                    && self.children().is_ok_and(|children| {
                        children
                            .iter()
                            .any(|child| child.class() == "SHELLDLL_DefView")
                    })
            }
        }
    }

    /// UAC prompt waiting on the taskbar. The exe is checked too, as any app can register the class.
    pub fn is_uac_prompt(&self) -> bool {
        self.class() == UAC_PROMPT_CLASS
            && self.process().exe_path().is_ok_and(|path| {
                path.as_os_str()
                    .eq_ignore_ascii_case(CONSENT_PATH.as_os_str())
            })
    }

    pub fn unminimize(&self) -> Result<()> {
        // consent.exe runs as SYSTEM so UIPI denies `ShowWindow`; activating the stand-in like
        // Alt+Tab does is what opens the prompt.
        if self.is_uac_prompt() {
            slu_utils::windows::switch_to_window(self.0.0 as isize);
            return Ok(());
        }
        self.set_state(WindowState::Restored)
    }

    pub fn set_state(&self, state: WindowState) -> Result<()> {
        if self.is_manageable_from_unelevated() {
            WindowsApi::show_window(self.0, to_show_command(state))
        } else {
            ServicePipe::request(SvcAction::ShowWindow {
                window: self.handle(),
                state,
            })
        }
    }

    pub fn set_state_async(&self, state: WindowState) -> Result<()> {
        if self.is_manageable_from_unelevated() {
            WindowsApi::show_window_async(self.0, to_show_command(state))
        } else {
            ServicePipe::request(SvcAction::ShowWindowAsync {
                window: self.handle(),
                state,
            })
        }
    }

    /// Queues the restore of a minimized window. Safe to queue again while the window is busy.
    pub fn restore_async(&self) -> Result<()> {
        let mut placement = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        // The documentation says the flags are always zero, in practice `WPF_RESTORETOMAXIMIZED` is
        // set. Without it, or if the call fails, this is a plain restore.
        let _ = unsafe { GetWindowPlacement(self.0, &mut placement) };
        self.set_state_async(restored_state(placement.flags))
    }

    pub fn set_rect(&self, rect: &Rect) -> Result<()> {
        if self.is_manageable_from_unelevated() {
            WindowsApi::set_position(
                self.0,
                None,
                &to_win32_rect(rect),
                SET_WINDOW_POS_FLAGS::default(),
            )
        } else {
            ServicePipe::request(SvcAction::SetWindowPosition {
                window: self.handle(),
                rect: rect.clone(),
                flags: 0,
            })
        }
    }

    pub fn set_z_order(&self, order: ZOrder) -> Result<()> {
        let order = match order {
            ZOrder::TopMost => HWND_TOPMOST,
            ZOrder::NoTopMost => HWND_NOTOPMOST,
            ZOrder::Top => HWND_TOP,
            ZOrder::Bottom => HWND_BOTTOM,
        };
        WindowsApi::set_z_order(self.0, order)
    }

    /// `SetWindowPos` inserts the window after (below) `other`.
    pub fn place_below(&self, other: &Self) -> Result<()> {
        WindowsApi::set_z_order(self.0, other.0)
    }

    pub fn close(&self) -> Result<()> {
        WindowsApi::post_message(self.0, WM_CLOSE, 0, 0)
    }

    pub fn is_resizable(&self) -> bool {
        WindowsApi::get_styles(self.0).contains(WS_SIZEBOX)
    }

    pub fn is_always_on_top(&self) -> bool {
        WindowsApi::get_ex_styles(self.0).contains(WS_EX_TOPMOST)
    }

    /// The caller already skips minimized windows.
    pub fn focus(&self) -> Result<()> {
        if Self::get_foregrounded().is_manageable_from_unelevated() {
            return WindowsApi::set_foreground(self.0);
        }
        ServicePipe::request_sync(SvcAction::SetForeground(self.handle()))?;
        if WindowsApi::get_foreground_window() == self.0 {
            HookManager::send((WindowEvent::Foregrounded, Window(*self)));
            Ok(())
        } else {
            Err("Failed to set foreground window".into())
        }
    }

    // Windows only, exposed through `WindowsWindowExt`.

    /// Application user model id asigned to the window via property-store or inherited from the process
    ///
    /// https://learn.microsoft.com/en-us/windows/win32/properties/props-system-appusermodel-id
    fn app_user_model_id(&self) -> Option<AppUserModelId> {
        if let Ok(umid) = WindowsApi::get_window_app_user_model_id(self.0) {
            return match WindowsApi::is_uwp_package_id(&umid) {
                true => Some(AppUserModelId::Appx(umid)),
                false => Some(AppUserModelId::PropertyStore(umid)),
            };
        }

        let process = self.process();
        if let Ok(umid) = process.package_app_user_model_id() {
            return Some(umid);
        }

        if self.is_electron() {
            let path = process.exe_path().ok()?;

            // special manual case like there's no way to call GetCurrentProcessExplicitAppUserModelID without code injection
            if path.file_name()?.to_string_lossy().to_lowercase() == "discord.exe" {
                return Some(AppUserModelId::PropertyStore(
                    "com.squirrel.Discord.Discord".to_string(),
                ));
            }

            let guard = StartMenuManager::instance();
            let item = guard.get_by_target(&path)?;
            Some(AppUserModelId::PropertyStore(item.umid.clone()?))
        } else {
            None
        }
    }

    /// Cloaked by a Seelen buffered animation (transient), not by the app or the shell.
    fn is_cloaked_by_seelen(&self) -> bool {
        WindowsApi::has_prop(self.0, "SluCloaked")
    }

    /// Removed from the taskbar via `ITaskbarList::DeleteTab`, which marks the window with this prop.
    fn is_taskbar_tab_deleted(&self) -> bool {
        WindowsApi::has_prop(self.0, "ITaskList_Deleted")
    }

    /// is the window an Application Frame Host
    fn is_frame(&self) -> Result<bool> {
        Ok(self
            .process()
            .exe_path()?
            .as_os_str()
            .eq_ignore_ascii_case(&*APP_FRAME_HOST_PATH))
    }

    /// will fail if the window is not a frame
    fn get_frame_creator(&self) -> Result<Option<Self>> {
        if !self.is_frame()? {
            return Err("Window is not a frame".into());
        }

        let title = Some(self.title());
        let class = Some("Windows.UI.Core.CoreWindow".to_owned());

        // frame creator is a child of the window while rendering
        if let Ok(hwnd) = WindowsApi::find_window(Some(self.0), None, title.clone(), class.clone())
        {
            return Ok(Some(Self(hwnd)));
        }

        // while minimized, not rendering, the creator is detached as an top level window
        if let Ok(hwnd) = WindowsApi::find_window(None, None, title, class) {
            return Ok(Some(Self(hwnd)));
        }

        Ok(None)
    }

    /// windows created on elevated process like task manager are not manageable from a non elevated process
    fn is_manageable_from_unelevated(&self) -> bool {
        self.process().open_handle().is_ok()
    }

    // Internal helpers.

    fn process(&self) -> Process {
        Process::from_id(self.process_id())
    }

    /// https://learn.microsoft.com/en-us/windows/win32/properties/props-system-appusermodel-preventpinning
    fn prevent_pinning(&self) -> bool {
        WindowsApi::get_window_prevent_pinning(self.0).unwrap_or(false)
    }

    /// https://learn.microsoft.com/en-us/windows/win32/properties/props-system-appusermodel-relaunchcommand
    fn relaunch_command(&self) -> Option<String> {
        WindowsApi::get_window_relaunch_command(self.0).ok()
    }

    /// https://learn.microsoft.com/en-us/windows/win32/properties/props-system-appusermodel-relaunchdisplaynameresource
    fn relaunch_display_name(&self) -> Option<String> {
        if let Ok(name) = WindowsApi::get_window_relaunch_display_name(self.0) {
            if name.starts_with("@") {
                return WindowsApi::resolve_indirect_string(&name).ok();
            }
            return Some(name);
        }
        None
    }

    /// https://learn.microsoft.com/en-us/windows/win32/properties/props-system-appusermodel-relaunchiconresource
    fn relaunch_icon(&self) -> Option<String> {
        WindowsApi::get_window_relaunch_icon_resource(self.0).ok()
    }
}

impl From<WindowHandle> for NativeWindow {
    fn from(address: WindowHandle) -> Self {
        Self(HWND(address as _))
    }
}

impl Debug for NativeWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Window")
            .field("handle", &self.0.0)
            .field("exe", &self.process().exe_name().unwrap_or_default())
            .field("class", &self.class())
            .field("title", &self.title())
            .finish()
    }
}

impl Display for NativeWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Window({:?})", self.0.0)
    }
}

/// Windows only concepts of a window, use it only from Windows specific code.
pub trait WindowsWindowExt {
    fn hwnd(&self) -> HWND;
    fn app_user_model_id(&self) -> Option<AppUserModelId>;
    fn relaunch_info(&self, umid: &Option<AppUserModelId>) -> Option<(Relaunch, bool)>;
    fn is_cloaked_by_seelen(&self) -> bool;
    fn is_taskbar_tab_deleted(&self) -> bool;
    fn is_frame(&self) -> Result<bool>;
    fn get_frame_creator(&self) -> Result<Option<Window>>;
    fn is_manageable_from_unelevated(&self) -> bool;
}

impl WindowsWindowExt for Window {
    fn hwnd(&self) -> HWND {
        self.0.0
    }

    fn app_user_model_id(&self) -> Option<AppUserModelId> {
        self.0.app_user_model_id()
    }

    fn relaunch_info(&self, umid: &Option<AppUserModelId>) -> Option<(Relaunch, bool)> {
        self.0.relaunch_info(umid)
    }

    fn is_cloaked_by_seelen(&self) -> bool {
        self.0.is_cloaked_by_seelen()
    }

    fn is_taskbar_tab_deleted(&self) -> bool {
        self.0.is_taskbar_tab_deleted()
    }

    fn is_frame(&self) -> Result<bool> {
        self.0.is_frame()
    }

    fn get_frame_creator(&self) -> Result<Option<Window>> {
        Ok(self.0.get_frame_creator()?.map(Window))
    }

    fn is_manageable_from_unelevated(&self) -> bool {
        self.0.is_manageable_from_unelevated()
    }
}

impl From<HWND> for Window {
    fn from(hwnd: HWND) -> Self {
        Self(NativeWindow(hwnd))
    }
}

fn to_show_command(state: WindowState) -> SHOW_WINDOW_CMD {
    match state {
        WindowState::Shown => SW_SHOW,
        WindowState::ShownNoActivate => SW_SHOWNOACTIVATE,
        WindowState::Hidden => SW_HIDE,
        WindowState::Normal => SW_NORMAL,
        WindowState::Minimized => SW_MINIMIZE,
        WindowState::ForceMinimized => SW_FORCEMINIMIZE,
        WindowState::Maximized => SW_MAXIMIZE,
        WindowState::Restored => SW_RESTORE,
    }
}

/// A second `SW_RESTORE` unmaximizes a window that the first one maximized, `SW_MAXIMIZE` doesn't.
fn restored_state(flags: WINDOWPLACEMENT_FLAGS) -> WindowState {
    if flags.contains(WPF_RESTORETOMAXIMIZED) {
        WindowState::Maximized
    } else {
        WindowState::Restored
    }
}

fn to_win32_rect(rect: &Rect) -> RECT {
    RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

fn from_win32_rect(rect: RECT) -> Rect {
    Rect {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::WPF_SETMINPOSITION;

    use super::*;

    #[test]
    fn only_windows_minimized_from_maximized_are_maximized() {
        let none = WINDOWPLACEMENT_FLAGS::default();
        assert_eq!(restored_state(none), WindowState::Restored);
        assert_eq!(restored_state(WPF_SETMINPOSITION), WindowState::Restored);

        for flags in [
            WPF_RESTORETOMAXIMIZED,
            WPF_RESTORETOMAXIMIZED | WPF_SETMINPOSITION,
        ] {
            assert_eq!(restored_state(flags), WindowState::Maximized);
        }
    }
}
