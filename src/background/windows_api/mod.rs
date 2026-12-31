mod devices;
pub mod event_window;
pub mod icon;
pub mod input;
pub mod msix;
pub mod pwsh;
pub mod types;
pub mod undocumented;
pub mod virtual_desktop;
pub mod window_badges;
// partially consumed (app badges), the rest will be used by a future refactor of toasts
#[allow(dead_code)]
pub mod wpn_service;

pub use devices::*;

use self::virtual_desktop::{
    CLSID_IMMERSIVE_SHELL, IApplicationViewCollectionVtbl, IID_APPLICATION_VIEW_COLLECTION,
    IID_APPLICATION_VIEW_COLLECTION_ALT, IID_VIRTUAL_DESKTOP_PINNED_APPS,
    IVirtualDesktopPinnedAppsVtbl, RawComPtr, SID_VIRTUAL_DESKTOP_PINNED_APPS, query_raw_service,
};

use itertools::Itertools;
use slu_utils::windows::{Com, MonitorEnumerator, WindowsString};
use types::ProcessInformationFlag;
use windows_core::{Interface, Owned, RuntimeType};
use windows_future::{AsyncStatus, IAsyncOperation};

use std::{
    collections::{HashMap, HashSet},
    ffi::{OsString, c_void},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    thread::sleep,
    time::Duration,
};

use windows::{
    ApplicationModel::AppInfo,
    Storage::Streams::{
        DataReader, DataWriter, IRandomAccessStreamReference, IRandomAccessStreamWithContentType,
        InMemoryRandomAccessStream, RandomAccessStreamReference,
    },
    Wdk::System::{
        SystemServices::PROCESS_EXTENDED_BASIC_INFORMATION,
        Threading::{NtQueryInformationProcess, ProcessBasicInformation},
    },
    Win32::{
        Devices::Display::{
            GetNumberOfPhysicalMonitorsFromHMONITOR, GetPhysicalMonitorsFromHMONITOR,
            PHYSICAL_MONITOR,
        },
        Foundation::{
            FILETIME, GetLastError, HANDLE, HMODULE, HWND, LPARAM, LUID, POINT, RECT,
            STATUS_SUCCESS, SetLastError, WIN32_ERROR, WPARAM,
        },
        Graphics::{
            Dwm::{
                DWM_CLOAKED_APP, DWM_CLOAKED_INHERITED, DWM_CLOAKED_SHELL, DWMWA_CLOAKED,
                DWMWA_EXTENDED_FRAME_BOUNDS, DWMWA_TRANSITIONS_FORCEDISABLED,
                DWMWA_VISIBLE_FRAME_BORDER_THICKNESS, DWMWINDOWATTRIBUTE, DwmGetWindowAttribute,
                DwmSetWindowAttribute,
            },
            Gdi::{
                GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFOEXW,
                MonitorFromPoint, MonitorFromWindow,
            },
        },
        Security::{
            AdjustTokenPrivileges,
            Authentication::Identity::{EXTENDED_NAME_FORMAT, GetUserNameExW},
            GetTokenInformation, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME,
            TOKEN_ADJUST_PRIVILEGES, TOKEN_ELEVATION, TOKEN_PRIVILEGES, TOKEN_QUERY,
            TokenElevation,
        },
        Storage::{
            EnhancedStorage::{
                PKEY_AppUserModel_ID, PKEY_AppUserModel_PreventPinning,
                PKEY_AppUserModel_RelaunchCommand, PKEY_AppUserModel_RelaunchDisplayNameResource,
                PKEY_AppUserModel_RelaunchIconResource, PKEY_AppUserModel_ToastActivatorCLSID,
                PKEY_FileDescription,
            },
            FileSystem::WIN32_FIND_DATAW,
        },
        System::{
            Com::{
                CLSCTX_LOCAL_SERVER, CoCreateInstance, IDispatch, IPersistFile, IServiceProvider,
                STGM_READ,
            },
            Environment::ExpandEnvironmentStringsW,
            LibraryLoader::GetModuleHandleW,
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS, SetSuspendState},
            RemoteDesktop::ProcessIdToSessionId,
            Shutdown::{
                EXIT_WINDOWS_FLAGS, ExitWindowsEx, InitiateShutdownW, LockWorkStation,
                SHUTDOWN_FLAGS, SHUTDOWN_REASON,
            },
            SystemInformation::{COMPUTER_NAME_FORMAT, GetComputerNameExW},
            Threading::{
                AttachThreadInput, GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId,
                GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_ACCESS_RIGHTS,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
            Variant::VARIANT,
        },
        UI::{
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Shell::{
                BHID_EnumItems, CSIDL_DESKTOP, IEnumShellItems, IShellBrowser, IShellDispatch2,
                IShellFolderViewDual, IShellItem2, IShellLinkW, IShellWindows,
                IVirtualDesktopManager, KF_FLAG_DEFAULT,
                PropertiesSystem::{GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreForWindow},
                SHCreateItemFromParsingName, SHELLEXECUTEINFOW, SHGetKnownFolderItem,
                SHGetKnownFolderPath, SHLoadIndirectString, SID_STopLevelBrowser,
                SIGDN_NORMALDISPLAY, SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH,
                ShellExecuteExW, ShellLink, ShellWindows, VirtualDesktopManager,
            },
            WindowsAndMessaging::{
                ASFW_ANY, AllowSetForegroundWindow, DispatchMessageW, FindWindowExW, GW_OWNER,
                GWL_EXSTYLE, GWL_STYLE, GetClassNameW, GetDesktopWindow, GetForegroundWindow,
                GetParent, GetPropW, GetWindow, GetWindowLongW, GetWindowRect, GetWindowTextW,
                GetWindowThreadProcessId, HWND_BROADCAST, IsIconic, IsWindow, IsWindowVisible,
                IsZoomed, MSG, PM_REMOVE, PeekMessageW, PostMessageW, SET_WINDOW_POS_FLAGS,
                SHOW_WINDOW_CMD, SW_SHOWNORMAL, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE,
                SWP_NOSIZE, SWP_NOZORDER, SendMessageW, SendNotifyMessageW, SetWindowPos,
                ShowWindow, ShowWindowAsync, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE,
                WM_SETTINGCHANGE, WS_SIZEBOX, WS_THICKFRAME,
            },
        },
    },
    core::{BSTR, GUID, PCWSTR},
};

use crate::{
    error::{AppError, Result, WindowsResultExt},
    platform::{
        hook::{HookManager, WindowEvent},
        window::Window,
    },
};

#[macro_export]
macro_rules! pcstr {
    ($s:literal) => {
        windows::core::s!($s)
    };
}

#[macro_export]
macro_rules! pcwstr {
    ($s:literal) => {
        windows::core::w!($s)
    };
}

#[macro_export]
macro_rules! hstring {
    ($s:literal) => {
        windows::core::h!($s)
    };
}

pub struct WindowsApi {}
impl WindowsApi {
    /// Blocks the calling thread until `op` completes, like `.join()`, but pumps
    /// the thread's window message queue while waiting instead of doing a plain
    /// `WaitForSingleObject`.
    ///
    /// Needed specifically for reading the *live* clipboard `DataPackageView`
    /// (see `clipboard::get_content_from_view`): its data may be served by
    /// another process' `DataPackage`, in which case completion is marshaled
    /// back to our STA thread via a window message. `IAsyncOperation::join()`
    /// waits for that with a raw `WaitForSingleObject`, which never dispatches
    /// the message — so on an STA thread that isn't otherwise pumping (e.g. one
    /// created with `Com::run_with_context` for a single one-off call), it
    /// deadlocks forever.
    ///
    /// Most other WinRT async calls in this codebase complete synchronously
    /// (in-process, local data) and don't need this — use plain `.join()` for
    /// those; reach for this only when profiling/testing shows the same
    /// cross-process-completion deadlock.
    pub fn join_pumped<T: RuntimeType + 'static>(op: &IAsyncOperation<T>) -> Result<T> {
        loop {
            if op.Status()? != AsyncStatus::Started {
                return Ok(op.GetResults()?);
            }
            unsafe {
                let mut msg = MSG::default();
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    pub fn module_handle_w() -> Result<HMODULE> {
        Ok(unsafe { GetModuleHandleW(None) }?)
    }

    pub fn send_message(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> Result<isize> {
        let result =
            unsafe { SendMessageW(hwnd, message, Some(WPARAM(wparam)), Some(LPARAM(lparam))) };
        Ok(result.0)
    }

    pub fn post_message(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> Result<()> {
        unsafe { PostMessageW(Some(hwnd), message, WPARAM(wparam), LPARAM(lparam))? };
        Ok(())
    }

    pub fn get_monitor_scale_factor(hmonitor: HMONITOR) -> Result<f64> {
        let mut dpi_x: u32 = 0;
        let mut _dpi_y: u32 = 0;
        unsafe { GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut _dpi_y)? };
        // 96 is the default DPI value on Windows
        Ok(dpi_x as f64 / 96_f64)
    }

    /// Behaviour is undefined if an invalid HWND is given
    /// https://docs.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowthreadprocessid
    pub fn window_thread_process_id(hwnd: HWND) -> (u32, u32) {
        let mut process_id: u32 = 0;

        let thread_id = unsafe {
            GetWindowThreadProcessId(hwnd, Option::from(std::ptr::addr_of_mut!(process_id)))
        };

        (process_id, thread_id)
    }

    pub fn find_window(
        parent: Option<HWND>,
        after: Option<HWND>,
        title: Option<String>,
        class: Option<impl Into<String>>,
    ) -> Result<HWND> {
        let title = WindowsString::from(title.unwrap_or_default());
        let class = WindowsString::from(class.map(Into::into).unwrap_or_default());
        let found = unsafe {
            FindWindowExW(
                parent,
                after,
                if class.is_empty() {
                    PCWSTR::null()
                } else {
                    class.as_pcwstr()
                },
                if title.is_empty() {
                    PCWSTR::null()
                } else {
                    title.as_pcwstr()
                },
            )
        }?;
        Ok(found)
    }

    pub fn current_process() -> HANDLE {
        unsafe { GetCurrentProcess() }
    }

    pub fn current_process_id() -> u32 {
        unsafe { GetCurrentProcessId() }
    }

    #[allow(dead_code)]
    pub fn current_thread_id() -> u32 {
        unsafe { GetCurrentThreadId() }
    }

    pub fn current_session_id() -> u32 {
        let process_id = Self::current_process_id();
        let mut session_id = 0;
        // this should never fail for own process
        unsafe { ProcessIdToSessionId(process_id, &mut session_id).expect("Can't get session id") };
        session_id
    }

    pub fn is_window(hwnd: HWND) -> bool {
        unsafe { IsWindow(Some(hwnd)) }.into()
    }

    pub fn is_window_visible(hwnd: HWND) -> bool {
        unsafe { IsWindowVisible(hwnd) }.into()
    }

    pub fn is_iconic(hwnd: HWND) -> bool {
        unsafe { IsIconic(hwnd) }.into()
    }

    pub fn is_zoomed(hwnd: HWND) -> bool {
        unsafe { IsZoomed(hwnd) }.into()
    }

    pub fn is_fullscreen(hwnd: HWND) -> Result<bool> {
        let styles = WindowsApi::get_styles(hwnd);
        if styles.contains(WS_THICKFRAME) {
            return Ok(false);
        }

        let rc_monitor = WindowsApi::monitor_rect(WindowsApi::monitor_from_window(hwnd))?;
        let window_rect = WindowsApi::get_inner_window_rect(hwnd)?;
        // Allow 1px tolerance: Electron/Chromium apps adjust their rect by 1px on focus loss
        // (borderless-maximized mode), which would otherwise break fullscreen detection.
        const TOLERANCE: i32 = 1;
        Ok(window_rect.left <= rc_monitor.left + TOLERANCE
            && window_rect.top <= rc_monitor.top + TOLERANCE
            && window_rect.right >= rc_monitor.right - TOLERANCE
            && window_rect.bottom >= rc_monitor.bottom - TOLERANCE)
    }

    /// Whether the window carries a (non-null) prop with this name.
    pub fn has_prop(hwnd: HWND, name: &str) -> bool {
        let name = WindowsString::from(name);
        !unsafe { GetPropW(hwnd, name.as_pcwstr()) }.0.is_null()
    }

    pub fn is_cloaked(hwnd: HWND) -> Result<bool> {
        let mut cloaked: u32 = 0;
        Self::dwm_get_window_attribute(hwnd, DWMWA_CLOAKED, &mut cloaked)?;
        Ok(matches!(
            cloaked,
            DWM_CLOAKED_APP | DWM_CLOAKED_SHELL | DWM_CLOAKED_INHERITED
        ))
    }

    pub fn is_cloaked_by_shell_only(hwnd: HWND) -> Result<bool> {
        let mut cloaked: u32 = 0;
        Self::dwm_get_window_attribute(hwnd, DWMWA_CLOAKED, &mut cloaked)?;
        Ok(cloaked == DWM_CLOAKED_SHELL)
    }

    /// Sets the visibility state of a window created by the calling thread (could cause a deadlock)
    ///
    /// The deadlock occurs if show_window is called for a window created on a different thread but in same process.
    /// Is safe to use for windows created by other processes
    ///
    /// Use this only if you need wait for the window to be visible, otherwise use show_window_async
    ///
    /// https://stackoverflow.com/questions/16881820/win32-api-deadlocks-while-using-different-threads
    /// https://stackoverflow.com/questions/15637124/whats-the-difference-between-showwindow-and-showwindowasync
    /// `ShowWindow`'s return value is the *previous* visibility of the window, not whether
    /// the call succeeded: it is `FALSE` for any window that was hidden, and `.ok()` would then
    /// report whatever stale error the thread carries. The only way to detect an actual
    /// failure (e.g. an invalid handle) is to clear the thread error state first and check it
    /// after a `FALSE` return.
    /// https://docs.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindow
    pub fn show_window(hwnd: HWND, command: SHOW_WINDOW_CMD) -> Result<()> {
        unsafe {
            SetLastError(WIN32_ERROR(0));
            if !ShowWindow(hwnd, command).as_bool() {
                let error = GetLastError();
                if error.is_err() {
                    return Err(windows::core::Error::from(error).into());
                }
            }
        }
        Ok(())
    }

    /// Same contract as [`Self::show_window`].
    /// https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-showwindowasync
    pub fn show_window_async(hwnd: HWND, command: SHOW_WINDOW_CMD) -> Result<()> {
        unsafe {
            SetLastError(WIN32_ERROR(0));
            if !ShowWindowAsync(hwnd, command).as_bool() {
                let error = GetLastError();
                if error.is_err() {
                    return Err(windows::core::Error::from(error).into());
                }
            }
        }
        Ok(())
    }

    pub fn get_styles(hwnd: HWND) -> WINDOW_STYLE {
        WINDOW_STYLE(unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32)
    }

    pub fn get_ex_styles(hwnd: HWND) -> WINDOW_EX_STYLE {
        WINDOW_EX_STYLE(unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32)
    }

    fn _set_position(
        hwnd: HWND,
        order: Option<HWND>,
        rect: RECT,
        flags: SET_WINDOW_POS_FLAGS,
    ) -> Result<()> {
        unsafe {
            SetWindowPos(
                hwnd,
                order,
                rect.left,
                rect.top,
                (rect.right - rect.left).abs(),
                (rect.bottom - rect.top).abs(),
                flags,
            )
            .filter_fake_error()?;
        }
        Ok(())
    }

    /// Similar to ShowWindow could cause a deadlock if the window is created on a different thread.
    ///
    /// Add the flag `SWP_ASYNCWINDOWPOS` to avoid that of if you don't need to wait for the window position to be set
    pub fn set_position(
        hwnd: HWND,
        order: Option<HWND>,
        rect: &RECT,
        flags: SET_WINDOW_POS_FLAGS,
    ) -> Result<()> {
        let flags = match order {
            Some(_) => flags,
            None => SWP_NOZORDER | flags,
        } | SWP_NOACTIVATE;
        Self::_set_position(hwnd, order, *rect, flags)
    }

    pub fn move_window(hwnd: HWND, rect: &RECT) -> Result<()> {
        Self::set_position(hwnd, None, rect, SWP_NOSIZE | SWP_ASYNCWINDOWPOS)
    }

    /// Per [`SetWindowPos`]'s docs: "To use SetWindowPos to bring a window to the top, the
    /// process that owns the window must have SetForegroundWindow permission." A background
    /// process/service usually doesn't have that permission (the same restriction
    /// [`WindowsApi::set_foreground`] works around), so a plain call can return success while
    /// silently leaving the real Z order unchanged: it still applies the `WS_EX_TOPMOST`
    /// extended style, so the pending restack only takes effect later, whenever this process
    /// happens to legitimately gain foreground rights (e.g. on the next real focus change) -
    /// which is exactly the "comes back on focus" symptom this works around. This hits
    /// non-activatable (`WS_EX_NOACTIVATE`) always-on-top windows hardest, since they never earn
    /// foreground rights on their own.
    ///
    /// The fix is the same [`AttachThreadInput`] trick used for [`SetForegroundWindow`]:
    /// attaching to the current foreground window's thread shares its input/activation state
    /// with this thread for the duration of the call, which satisfies the permission check
    /// without actually moving focus (`SWP_NOACTIVATE` is still set below).
    ///
    /// [`SetWindowPos`]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowpos
    /// [`SetForegroundWindow`]: https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setforegroundwindow
    pub fn set_z_order(hwnd: HWND, order: HWND) -> Result<()> {
        let foreground = unsafe { GetForegroundWindow() };
        let foreground_thread = unsafe { GetWindowThreadProcessId(foreground, None) };
        let current_thread = unsafe { GetCurrentThreadId() };

        let attached = foreground_thread != 0
            && foreground_thread != current_thread
            && unsafe { AttachThreadInput(current_thread, foreground_thread, true) }.as_bool();

        let result =
            Self::set_position(hwnd, Some(order), &RECT::default(), SWP_NOMOVE | SWP_NOSIZE);

        if attached {
            let _ = unsafe { AttachThreadInput(current_thread, foreground_thread, false) };
        }

        result
    }

    /// https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getforegroundwindow
    /// If not interactive session will always return null (lock screen) or while changing active window.
    pub fn get_foreground_window() -> HWND {
        unsafe { GetForegroundWindow() }
    }

    pub fn set_foreground(target_hwnd: HWND) -> Result<()> {
        let window = Window::from(target_hwnd);

        slu_utils::windows::set_foreground(target_hwnd.0 as isize)?;

        // event sometimes is not emitted, so we manually emit it, this will cause 2 foreground events
        // if original was recieved, btw having it twice is better than nothing
        HookManager::event_tx().send((WindowEvent::Foregrounded, window))?;
        Ok(())
    }

    pub fn open_process(
        access_rights: PROCESS_ACCESS_RIGHTS,
        inherit_handle: bool,
        process_id: u32,
    ) -> Result<Owned<HANDLE>> {
        unsafe {
            let handled = OpenProcess(access_rights, inherit_handle, process_id)?;
            Ok(Owned::new(handled))
        }
    }

    pub fn open_current_process_token() -> Result<Owned<HANDLE>> {
        let mut token_handle = HANDLE::default();
        unsafe {
            OpenProcessToken(
                Self::current_process(),
                TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
                &mut token_handle,
            )?;

            if token_handle.is_invalid() {
                return Err("OpenProcessToken failed".into());
            }
            Ok(Owned::new(token_handle))
        }
    }

    pub fn get_luid(system: PCWSTR, name: PCWSTR) -> Result<LUID> {
        let mut luid = LUID::default();
        unsafe { LookupPrivilegeValueW(system, name, &mut luid)? };
        Ok(luid)
    }

    pub fn enable_privilege(name: PCWSTR) -> Result<()> {
        let token_handle = Self::open_current_process_token()?;
        let mut tkp = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };

        tkp.Privileges[0].Luid = Self::get_luid(PCWSTR::null(), name)?;
        tkp.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;

        unsafe { AdjustTokenPrivileges(*token_handle, false, Some(&tkp), 0, None, None)? };
        Ok(())
    }

    pub fn get_parent(hwnd: HWND) -> Result<HWND> {
        Ok(unsafe { GetParent(hwnd)? })
    }

    pub fn get_owner(hwnd: HWND) -> Result<HWND> {
        Ok(unsafe { GetWindow(hwnd, GW_OWNER)? })
    }

    pub fn get_desktop_window() -> HWND {
        unsafe { GetDesktopWindow() }
    }

    pub fn is_process_frozen(process_id: u32) -> Result<bool> {
        let data = Self::process_basic_information(process_id)?;
        Ok(unsafe { data.Anonymous.Flags } & ProcessInformationFlag::IsFrozen as u32 != 0)
    }

    /// Id of the process that created `process_id`. It may have exited since, and its id
    /// may have been reused by another process: compare the creation times to be sure.
    pub fn parent_process_id(process_id: u32) -> Result<u32> {
        let data = Self::process_basic_information(process_id)?;
        Ok(u32::try_from(data.BasicInfo.InheritedFromUniqueProcessId)?)
    }

    fn process_basic_information(process_id: u32) -> Result<PROCESS_EXTENDED_BASIC_INFORMATION> {
        let handle = Self::open_process(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id)?;
        unsafe {
            let mut buffer: [PROCESS_EXTENDED_BASIC_INFORMATION; 1] = std::mem::zeroed();
            let status = NtQueryInformationProcess(
                *handle,
                ProcessBasicInformation,
                buffer.as_mut_ptr() as _,
                std::mem::size_of::<PROCESS_EXTENDED_BASIC_INFORMATION>() as _,
                0u32 as _,
            );

            if status != STATUS_SUCCESS {
                return Err(format!(
                    "NtQueryInformationProcess failed with status: {:x}",
                    status.0
                )
                .into());
            }

            Ok(buffer[0])
        }
    }

    /// Falls back to `get_process_path_by_pid` for processes we are not allowed to open.
    pub fn exe_path_by_process(process_id: u32) -> Result<OsString> {
        Self::exe_path_by_process_handle(process_id)
            .or_else(|err| Self::get_process_path_by_pid(process_id).map_err(|_| err))
    }

    fn exe_path_by_process_handle(process_id: u32) -> Result<OsString> {
        let mut path = WindowsString::new_to_fill(1024);
        let handle = Self::open_process(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id)?;
        unsafe {
            QueryFullProcessImageNameW(*handle, PROCESS_NAME_WIN32, path.as_pwstr(), &mut 1024)?;
        }
        Ok(path.to_os_string())
    }

    /// Creation time of the process as a FILETIME (100ns intervals since 1601-01-01 UTC).
    pub fn process_creation_time(process_id: u32) -> Result<u64> {
        let handle = Self::open_process(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id)?;
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        unsafe { GetProcessTimes(*handle, &mut creation, &mut exit, &mut kernel, &mut user)? };
        Ok(((creation.dwHighDateTime as u64) << 32) | creation.dwLowDateTime as u64)
    }

    pub fn get_class(hwnd: HWND) -> Result<String> {
        let mut text: [u16; 512] = [0; 512];
        let len = unsafe { GetClassNameW(hwnd, &mut text) };
        let length = usize::try_from(len).unwrap_or(0);
        Ok(String::from_utf16(&text[..length])?)
    }

    pub fn get_shell_item(path: &Path) -> Result<IShellItem2> {
        let wide_path: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        let item = unsafe { SHCreateItemFromParsingName(PCWSTR(wide_path.as_ptr()), None)? };
        Ok(item)
    }

    pub fn get_property_store_for_window(hwnd: HWND) -> Result<IPropertyStore> {
        Ok(unsafe { SHGetPropertyStoreForWindow(hwnd)? })
    }

    /// https://learn.microsoft.com/en-us/windows/win32/properties/props-system-appusermodel-id
    pub fn get_window_app_user_model_id(hwnd: HWND) -> Result<String> {
        let store = Self::get_property_store_for_window(hwnd)?;
        let value = unsafe { store.GetValue(&PKEY_AppUserModel_ID)? };
        if value.is_empty() {
            return Err("No AppUserModel_ID".into());
        }
        Ok(BSTR::try_from(&value)?.to_string())
    }

    pub fn get_window_prevent_pinning(hwnd: HWND) -> Result<bool> {
        let store = Self::get_property_store_for_window(hwnd)?;
        let value = unsafe { store.GetValue(&PKEY_AppUserModel_PreventPinning)? };
        if value.is_empty() {
            return Err("No AppUserModel_PreventPinning".into());
        }
        Ok(bool::try_from(&value)?)
    }

    /// https://learn.microsoft.com/en-us/windows/win32/properties/props-system-appusermodel-relaunchcommand
    pub fn get_window_relaunch_command(hwnd: HWND) -> Result<String> {
        let store = Self::get_property_store_for_window(hwnd)?;
        let value = unsafe { store.GetValue(&PKEY_AppUserModel_RelaunchCommand)? };
        if value.is_empty() {
            return Err("No AppUserModel_RelaunchCommand".into());
        }
        Ok(BSTR::try_from(&value)?.to_string())
    }

    /// https://learn.microsoft.com/en-us/windows/win32/properties/props-system-appusermodel-relaunchdisplaynameresource
    pub fn get_window_relaunch_display_name(hwnd: HWND) -> Result<String> {
        let store = Self::get_property_store_for_window(hwnd)?;
        let value = unsafe { store.GetValue(&PKEY_AppUserModel_RelaunchDisplayNameResource)? };
        if value.is_empty() {
            return Err("No AppUserModel_RelaunchDisplayName".into());
        }
        Ok(BSTR::try_from(&value)?.to_string())
    }

    /// https://learn.microsoft.com/en-us/windows/win32/properties/props-system-appusermodel-relaunchiconresource
    pub fn get_window_relaunch_icon_resource(hwnd: HWND) -> Result<String> {
        let store = Self::get_property_store_for_window(hwnd)?;
        let value = unsafe { store.GetValue(&PKEY_AppUserModel_RelaunchIconResource)? };
        if value.is_empty() {
            return Err("No AppUserModel_RelaunchIconResource".into());
        }
        Ok(BSTR::try_from(&value)?.to_string())
    }

    pub fn is_uwp_package_id(package_id: &str) -> bool {
        Self::get_uwp_app_info(package_id).is_ok()
    }

    pub fn get_uwp_app_info(umid: &str) -> Result<AppInfo> {
        let app_info = AppInfo::GetFromAppUserModelId(&umid.into())?;
        Ok(app_info)
    }

    /// return the program, arguments and working directory as stored in the shortcut
    pub fn resolve_lnk_target(lnk_path: &Path) -> Result<(PathBuf, OsString, PathBuf)> {
        Com::run_with_context(|| {
            let shell_link: IShellLinkW = Com::create_instance(&ShellLink)?;
            let lnk_wide = lnk_path
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect_vec();

            let persist_file: IPersistFile = shell_link.cast()?;
            unsafe { persist_file.Load(PCWSTR(lnk_wide.as_ptr()), STGM_READ)? };

            let mut target_path = WindowsString::new_to_fill(1024);
            let mut idk = WIN32_FIND_DATAW::default();
            unsafe { shell_link.GetPath(target_path.as_mut_slice(), &mut idk, 0)? };
            target_path = Self::resolve_environment_variables(&target_path)?;

            let mut arguments = WindowsString::new_to_fill(1024);
            unsafe { shell_link.GetArguments(arguments.as_mut_slice())? };

            let mut working_dir = WindowsString::new_to_fill(1024);
            unsafe { shell_link.GetWorkingDirectory(working_dir.as_mut_slice())? };
            let working_dir = Self::resolve_environment_variables(&working_dir)?;

            Ok((
                target_path.to_os_string().into(),
                arguments.to_os_string(),
                working_dir.to_os_string().into(),
            ))
        })
    }

    pub fn resolve_lnk_custom_icon_path(lnk_path: &Path) -> Result<(PathBuf, i32)> {
        Com::run_with_context(|| {
            let shell_link: IShellLinkW = Com::create_instance(&ShellLink)?;
            let lnk_wide = lnk_path
                .as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect_vec();

            let persist_file: IPersistFile = shell_link.cast()?;
            unsafe { persist_file.Load(PCWSTR(lnk_wide.as_ptr()), STGM_READ)? };

            let mut icon_path = WindowsString::new_to_fill(1024);
            let mut icon_idx = 0;
            unsafe { shell_link.GetIconLocation(icon_path.as_mut_slice(), &mut icon_idx)? };

            if icon_path.is_empty() {
                return Err("There is no custom icon for this link file".into());
            }

            icon_path = Self::resolve_environment_variables(&icon_path)?;
            Ok((PathBuf::from(icon_path.to_os_string()), icon_idx))
        })
    }

    /// https://learn.microsoft.com/en-us/windows/win32/api/shlwapi/nf-shlwapi-shloadindirectstring
    /// Extracts a specified text resource when given that resource in the form of an indirect string
    /// (a string that begins with the '@' symbol).
    pub fn resolve_indirect_string(text: &str) -> Result<String> {
        let source = WindowsString::from_str(text);
        let mut out = WindowsString::new_to_fill(1024);
        unsafe { SHLoadIndirectString(source.as_pcwstr(), out.as_mut_slice(), None)? };
        Ok(out.to_string())
    }

    /// https://learn.microsoft.com/en-us/windows/win32/api/processenv/nf-processenv-expandenvironmentstringsw
    /// Expands all environment variables in a string (for example, %PATH%).
    pub fn resolve_environment_variables(source: &WindowsString) -> Result<WindowsString> {
        let len = unsafe { ExpandEnvironmentStringsW(source.as_pcwstr(), None) };
        let mut out = WindowsString::new_to_fill(len as usize);
        unsafe { ExpandEnvironmentStringsW(source.as_pcwstr(), Some(out.as_mut_slice())) };
        Ok(out)
    }

    pub fn get_executable_display_name(path: &Path) -> Result<String> {
        Com::run_with_context(|| unsafe {
            let shell_item = Self::get_shell_item(path)?;
            let text = shell_item
                .GetString(&PKEY_FileDescription)
                .or_else(|_| shell_item.GetDisplayName(SIGDN_NORMALDISPLAY))?;
            Ok(WindowsString::from(text).to_string())
        })
    }

    pub fn get_file_umid(path: &Path) -> Result<String> {
        Com::run_with_context(|| unsafe {
            let shell_item = Self::get_shell_item(path)?;
            let store: IPropertyStore = shell_item.GetPropertyStore(GPS_DEFAULT)?;
            let value = store.GetValue(&PKEY_AppUserModel_ID)?;
            if value.is_empty() {
                return Err("No AppUserModel_ID".into());
            }
            Ok(value.to_string())
        })
    }

    pub fn get_file_toast_activator(path: &Path) -> Result<String> {
        Com::run_with_context(|| unsafe {
            let shell_item = Self::get_shell_item(path)?;
            let store: IPropertyStore = shell_item.GetPropertyStore(GPS_DEFAULT)?;
            let value = store.GetValue(&PKEY_AppUserModel_ToastActivatorCLSID)?;
            if value.is_empty() {
                return Err("No AppUserModel ToastActivator CLSID".into());
            }
            Ok(value
                .to_string()
                .trim_start_matches("{")
                .trim_end_matches("}")
                .to_owned())
        })
    }

    /// Same as [`Self::get_file_umid`] + [`Self::get_file_toast_activator`], but creating the
    /// shell item and its property store only once.
    pub fn get_file_umid_and_toast_activator(path: &Path) -> (Option<String>, Option<String>) {
        Com::run_with_context::<_, _, AppError>(|| unsafe {
            let shell_item = Self::get_shell_item(path)?;
            let store: IPropertyStore = shell_item.GetPropertyStore(GPS_DEFAULT)?;
            let umid = store
                .GetValue(&PKEY_AppUserModel_ID)
                .ok()
                .filter(|value| !value.is_empty())
                .map(|value| value.to_string());
            let toast_activator = store
                .GetValue(&PKEY_AppUserModel_ToastActivatorCLSID)
                .ok()
                .filter(|value| !value.is_empty())
                .map(|value| {
                    value
                        .to_string()
                        .trim_start_matches("{")
                        .trim_end_matches("}")
                        .to_owned()
                });
            Ok((umid, toast_activator))
        })
        .unwrap_or_default()
    }

    pub fn get_window_text(hwnd: HWND) -> String {
        let mut text: [u16; 512] = [0; 512];
        let len = unsafe { GetWindowTextW(hwnd, &mut text) };
        let length = usize::try_from(len).unwrap_or(0);
        String::from_utf16(&text[..length]).unwrap_or("".to_owned())
    }

    pub fn dwm_get_window_attribute<T>(
        hwnd: HWND,
        attribute: DWMWINDOWATTRIBUTE,
        value: &mut T,
    ) -> Result<()> {
        unsafe {
            DwmGetWindowAttribute(
                hwnd,
                attribute,
                (value as *mut T).cast(),
                u32::try_from(std::mem::size_of::<T>())?,
            )?;
        }
        Ok(())
    }

    pub fn dwm_set_window_attribute<T>(
        hwnd: HWND,
        attribute: DWMWINDOWATTRIBUTE,
        value: &T,
    ) -> Result<()> {
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attribute,
                (value as *const T).cast(),
                u32::try_from(std::mem::size_of::<T>())?,
            )?;
        }
        Ok(())
    }

    /// Disables the system show/hide animations (fade, minimize, etc.) of the window.
    pub fn set_system_transitions_disabled(hwnd: HWND, disabled: bool) -> Result<()> {
        let value = windows_core::BOOL::from(disabled);
        Self::dwm_set_window_attribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &value)
    }

    /// Get the window rect including drop shadow
    pub fn get_outer_window_rect(hwnd: HWND) -> Result<RECT> {
        let mut rect = RECT::default();
        unsafe { GetWindowRect(hwnd, &mut rect)? };
        Ok(rect)
    }

    fn get_window_thickness(hwnd: HWND) -> u32 {
        let mut thickness = 0u32;
        let _ = Self::dwm_get_window_attribute(
            hwnd,
            DWMWA_VISIBLE_FRAME_BORDER_THICKNESS,
            &mut thickness,
        );
        thickness
    }

    /// return the window rect excluding drop shadow & thick border
    /// https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowrect#remarks
    pub fn get_inner_window_rect(hwnd: HWND) -> Result<RECT> {
        let mut rect = RECT::default();
        if Self::dwm_get_window_attribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &mut rect).is_err() {
            rect = Self::get_outer_window_rect(hwnd)?;
        }

        let styles = Self::get_styles(hwnd);
        if styles.contains(WS_THICKFRAME) || styles.contains(WS_SIZEBOX) {
            let thickness = Self::get_window_thickness(hwnd) as i32;
            rect.left += thickness;
            rect.top += thickness;
            rect.right -= thickness;
            rect.bottom -= thickness;
        }

        Ok(rect)
    }

    pub fn monitor_from_window(hwnd: HWND) -> HMONITOR {
        unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY) }
    }

    pub fn monitor_from_point(point: &seelen_core::Point) -> HMONITOR {
        unsafe {
            MonitorFromPoint(
                POINT {
                    x: point.x,
                    y: point.y,
                },
                MONITOR_DEFAULTTOPRIMARY,
            )
        }
    }

    pub fn primary_monitor() -> HMONITOR {
        unsafe { MonitorFromWindow(GetDesktopWindow(), MONITOR_DEFAULTTOPRIMARY) }
    }

    pub fn get_physical_monitors(monitor: HMONITOR) -> Result<Vec<PHYSICAL_MONITOR>> {
        let mut c_physical_monitors: u32 = 0;
        let mut p_physical_monitors: Vec<PHYSICAL_MONITOR> = Vec::new();
        unsafe {
            GetNumberOfPhysicalMonitorsFromHMONITOR(monitor, &mut c_physical_monitors)?;
            p_physical_monitors.resize(c_physical_monitors as usize, std::mem::zeroed());
            GetPhysicalMonitorsFromHMONITOR(monitor, p_physical_monitors.as_mut())?;
        };
        Ok(p_physical_monitors)
    }

    /// https://learn.microsoft.com/en-us/windows/win32/gdi/the-virtual-screen
    ///
    /// `GetSystemMetrics(SM_*VIRTUALSCREEN)` is cached by the system and is only refreshed
    /// once the calling thread processes a `WM_DISPLAYCHANGE` message. Callers that don't pump
    /// that message (e.g. background/async command threads, or windows reparented as children
    /// via `SetParent` which stop receiving broadcasted messages) can observe a stale virtual
    /// screen rect right after a monitor hotplug. Compute the rect instead from a live monitor
    /// enumeration, which is always accurate.
    pub fn virtual_screen_rect() -> Result<RECT> {
        let monitors = MonitorEnumerator::enumerate_win32()?;
        let mut rect = RECT::default();
        for (idx, monitor) in monitors.iter().enumerate() {
            let m_rect = Self::monitor_rect(*monitor)?;
            if idx == 0 {
                rect.left = m_rect.left;
                rect.top = m_rect.top;
                rect.right = m_rect.right;
                rect.bottom = m_rect.bottom;
                continue;
            }
            rect.left = rect.left.min(m_rect.left);
            rect.top = rect.top.min(m_rect.top);
            rect.right = rect.right.max(m_rect.right);
            rect.bottom = rect.bottom.max(m_rect.bottom);
        }
        Ok(rect)
    }

    pub fn monitor_info(hmonitor: HMONITOR) -> Result<MONITORINFOEXW> {
        let mut ex_info = MONITORINFOEXW::default();
        ex_info.monitorInfo.cbSize = u32::try_from(std::mem::size_of::<MONITORINFOEXW>())?;
        unsafe { GetMonitorInfoW(hmonitor, &mut ex_info.monitorInfo).ok() }?;
        Ok(ex_info)
    }

    pub fn monitor_rect(hmonitor: HMONITOR) -> Result<RECT> {
        Ok(Self::monitor_info(hmonitor)?.monitorInfo.rcMonitor)
    }

    /// returns the difference between outer window rect and inner window rect
    pub fn shadow_rect(hwnd: HWND) -> Result<RECT> {
        let outer_rect = Self::get_outer_window_rect(hwnd)?;
        let inner_rect = Self::get_inner_window_rect(hwnd)?;
        Ok(RECT {
            left: outer_rect.left - inner_rect.left,
            top: outer_rect.top - inner_rect.top,
            right: outer_rect.right - inner_rect.right,
            bottom: outer_rect.bottom - inner_rect.bottom,
        })
    }

    pub fn get_virtual_desktop_manager() -> Result<IVirtualDesktopManager> {
        Ok(Com::create_instance(&VirtualDesktopManager)?)
    }

    pub fn get_virtual_desktop_id(hwnd: HWND) -> Result<GUID> {
        Com::run_with_context(|| {
            let manager = Self::get_virtual_desktop_manager()?;
            let mut desktop_id = GUID::zeroed();
            let mut attempt = 0;
            while desktop_id.to_u128() == 0 && attempt < 10 {
                attempt += 1;
                if let Ok(desktop) = unsafe { manager.GetWindowDesktopId(hwnd) } {
                    desktop_id = desktop;
                }
                if desktop_id.to_u128() == 0 {
                    sleep(Duration::from_millis(30));
                }
            }
            if desktop_id.to_u128() == 0 {
                return Err(format!("Failed to get desktop id for: {hwnd:?}").into());
            }
            Ok(desktop_id)
        })
    }

    /// Moves a foreign top-level window onto the current native virtual desktop using
    /// `ImmersiveShell` -> `IApplicationViewCollection::GetViewForHwnd` +
    /// `IVirtualDesktopPinnedApps` (`PinView` + `UnpinView`).
    ///
    /// Returns `Ok(true)` if the window was already pinned across all native desktops (left
    /// pinned), or `Ok(false)` if it was unpinned and moved onto the current native desktop.
    pub fn move_window_to_current_virtual_desktop(hwnd: HWND) -> Result<bool> {
        Com::run_with_context(|| {
            let service_provider: IServiceProvider =
                unsafe { CoCreateInstance(&CLSID_IMMERSIVE_SHELL, None, CLSCTX_LOCAL_SERVER)? };

            let view_collection = query_raw_service(
                &service_provider,
                &IID_APPLICATION_VIEW_COLLECTION,
                &IID_APPLICATION_VIEW_COLLECTION,
            )
            .or_else(|_| {
                query_raw_service(
                    &service_provider,
                    &IID_APPLICATION_VIEW_COLLECTION_ALT,
                    &IID_APPLICATION_VIEW_COLLECTION_ALT,
                )
            })?;

            let mut raw_view: *mut std::ffi::c_void = std::ptr::null_mut();
            let hr = unsafe {
                let vtbl =
                    &*(*(view_collection.as_raw() as *const *const IApplicationViewCollectionVtbl));
                (vtbl.get_view_for_hwnd)(view_collection.as_raw(), hwnd, &mut raw_view)
            };
            hr.ok()?;
            let view = RawComPtr::from_raw(raw_view).ok_or("GetViewForHwnd returned null view")?;

            let pinned_apps = query_raw_service(
                &service_provider,
                &SID_VIRTUAL_DESKTOP_PINNED_APPS,
                &IID_VIRTUAL_DESKTOP_PINNED_APPS,
            )?;

            let mut is_pinned = windows_core::BOOL::default();
            let hr = unsafe {
                let vtbl =
                    &*(*(pinned_apps.as_raw() as *const *const IVirtualDesktopPinnedAppsVtbl));
                (vtbl.is_view_pinned)(pinned_apps.as_raw(), view.as_raw(), &mut is_pinned)
            };
            hr.ok()?;
            if is_pinned.as_bool() {
                return Ok(true);
            }

            unsafe {
                let vtbl =
                    &*(*(pinned_apps.as_raw() as *const *const IVirtualDesktopPinnedAppsVtbl));
                (vtbl.pin_view)(pinned_apps.as_raw(), view.as_raw()).ok()?;
                (vtbl.unpin_view)(pinned_apps.as_raw(), view.as_raw()).ok()?;
            }
            Ok(false)
        })
    }

    /// https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-exitwindowsex
    pub fn exit_windows(flags: EXIT_WINDOWS_FLAGS, reason: SHUTDOWN_REASON) -> Result<()> {
        WindowsApi::enable_privilege(SE_SHUTDOWN_NAME)?;
        unsafe { ExitWindowsEx(flags, reason) }?;
        Ok(())
    }

    /// https://learn.microsoft.com/en-us/windows/win32/api/winreg/nf-winreg-initiateshutdownw
    pub fn initiate_shutdown(flags: SHUTDOWN_FLAGS, reason: SHUTDOWN_REASON) -> Result<()> {
        WindowsApi::enable_privilege(SE_SHUTDOWN_NAME)?;
        let code = unsafe { InitiateShutdownW(PCWSTR::null(), PCWSTR::null(), 0, flags, reason) };
        WIN32_ERROR(code).ok()?;
        Ok(())
    }

    /// https://learn.microsoft.com/en-us/windows/win32/api/powrprof/nf-powrprof-setsuspendstate
    pub fn set_suspend_state(hibernate: bool) -> Result<()> {
        WindowsApi::enable_privilege(SE_SHUTDOWN_NAME)?;
        let success = unsafe { SetSuspendState(hibernate, false, false) };
        if !success {
            return Err("Failed to set suspend state".into());
        }
        Ok(())
    }

    pub fn is_elevated() -> Result<bool> {
        unsafe {
            let mut elevation = TOKEN_ELEVATION::default();
            let mut ret_len = 0;

            let token_handle = Self::open_current_process_token()?;
            GetTokenInformation(
                *token_handle,
                TokenElevation,
                Some(&mut elevation as *mut _ as *mut _),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut ret_len,
            )?;
            Ok(elevation.TokenIsElevated != 0)
        }
    }

    pub fn get_system_power_status() -> Result<SYSTEM_POWER_STATUS> {
        let mut power_status = SYSTEM_POWER_STATUS::default();
        unsafe {
            GetSystemPowerStatus(&mut power_status as _)?;
        }
        Ok(power_status)
    }

    pub fn stream_to_dynamic_image(
        stream: IRandomAccessStreamWithContentType,
    ) -> Result<image::DynamicImage> {
        let size = stream.Size()?;
        let mut buffer = vec![0u8; size as usize];

        let input_stream = stream.GetInputStreamAt(0)?;
        let data_reader = DataReader::CreateDataReader(&input_stream)?;

        data_reader.LoadAsync(size as u32)?.join()?;
        data_reader.ReadBytes(&mut buffer)?;

        let image = image::load_from_memory(&buffer)?;
        Ok(image)
    }

    pub fn extract_thumbnail_from_stream(
        stream: IRandomAccessStreamWithContentType,
    ) -> Result<PathBuf> {
        let image = Self::stream_to_dynamic_image(stream)?.to_rgba8();
        let webp_bytes =
            webp::Encoder::from_rgba(image.as_raw(), image.width(), image.height()).encode(90.0);
        let image_path = std::env::temp_dir().join(format!("{}.webp", uuid::Uuid::new_v4()));
        std::fs::write(&image_path, &*webp_bytes)?;
        Ok(image_path)
    }

    pub fn extract_thumbnail_from_ref(stream: IRandomAccessStreamReference) -> Result<PathBuf> {
        Self::extract_thumbnail_from_stream(stream.OpenReadAsync()?.join()?)
    }

    pub fn dynamic_image_to_webp_base64(image: image::DynamicImage) -> Result<String> {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let mut buf = Vec::new();
        image.write_to(
            &mut std::io::Cursor::new(&mut buf),
            image::ImageFormat::WebP,
        )?;
        Ok(STANDARD.encode(&buf))
    }

    /// Decodes a base64-encoded WebP image and wraps it as a
    /// `IRandomAccessStreamReference` suitable for `DataPackage::SetBitmap`.
    pub fn webp_base64_to_random_access_stream_ref(
        base64_webp: &str,
    ) -> Result<RandomAccessStreamReference> {
        use base64::{Engine, engine::general_purpose::STANDARD};

        let webp_bytes = STANDARD.decode(base64_webp)?;
        let image = image::load_from_memory(&webp_bytes)?;

        let mut png_bytes = Vec::new();
        image.write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            image::ImageFormat::Png,
        )?;

        let stream = InMemoryRandomAccessStream::new()?;
        let output = stream.GetOutputStreamAt(0)?;
        let writer = DataWriter::CreateDataWriter(&output)?;
        writer.WriteBytes(&png_bytes)?;
        writer.StoreAsync()?.join()?;
        output.FlushAsync()?.join()?;

        RandomAccessStreamReference::CreateFromStream(&stream).map_err(Into::into)
    }

    pub fn lock_machine() -> Result<()> {
        unsafe { Ok(LockWorkStation()?) }
    }

    // get current thread owner username
    pub fn get_username(format: EXTENDED_NAME_FORMAT) -> Result<String> {
        let mut size = 0;
        unsafe { GetUserNameExW(format, None, &mut size) };
        let mut name = WindowsString::new_to_fill(size as usize);
        let sucess = unsafe { GetUserNameExW(format, Some(name.as_pwstr()), &mut size) };
        if !sucess {
            return Err("Failed to get username".into());
        }
        Ok(name.to_string())
    }

    pub fn get_computer_name(format: COMPUTER_NAME_FORMAT) -> Result<String> {
        let mut name = WindowsString::new_to_fill(1024);
        unsafe { GetComputerNameExW(format, Some(name.as_pwstr()), &mut 1024)? };
        Ok(name.to_string())
    }

    /// https://learn.microsoft.com/en-us/windows/win32/shell/knownfolderid
    pub fn known_folder(folder_id: windows::core::GUID) -> Result<PathBuf> {
        let path = unsafe { SHGetKnownFolderPath(&folder_id, KF_FLAG_DEFAULT, None)? };
        Ok(PathBuf::from(OsString::from_wide(unsafe {
            path.as_wide()
        })))
    }

    /// Resolve paths with folder ids in the form of "{GUID}\path\to\file"
    ///
    /// https://learn.microsoft.com/en-us/windows/win32/shell/knownfolderid
    pub fn resolve_guid_path<S: AsRef<str>>(path: S) -> Result<PathBuf> {
        let parts = path.as_ref().split("\\");
        let mut path_buf = PathBuf::new();

        for (idx, part) in parts.into_iter().enumerate() {
            if part.starts_with("{") && part.ends_with("}") {
                let guid = part.trim_start_matches('{').trim_end_matches('}');
                path_buf.push(Self::known_folder(GUID::try_from(guid)?)?);
            } else if idx == 0 {
                return Ok(PathBuf::from(path.as_ref()));
            } else {
                path_buf.push(part);
            }
        }

        Ok(path_buf)
    }

    #[allow(dead_code)]
    pub fn known_folder_item(folder_id: windows::core::GUID) -> Result<()> {
        let item: IShellItem2 = unsafe { SHGetKnownFolderItem(&folder_id, KF_FLAG_DEFAULT, None)? };
        let enumerator: IEnumShellItems = unsafe { item.BindToHandler(None, &BHID_EnumItems)? };

        loop {
            let mut items = [None; 1];
            let mut fetched = 0u32;

            unsafe { enumerator.Next(&mut items, Some(&mut fetched))? };

            if fetched == 0 {
                break;
            }

            if let Some(item) = &items[0] {
                let item: IShellItem2 = item.cast()?;
                // Obtener el nombre para mostrar
                let display_name = unsafe {
                    item.GetDisplayName(SIGDN_NORMALDISPLAY)?
                        .to_hstring()
                        .to_os_string()
                };
                let umid = unsafe {
                    item.GetString(&PKEY_AppUserModel_ID)
                        .ok()
                        .map(|s| s.to_hstring().to_os_string())
                };
                println!("- {} // {:?}", display_name.display(), umid);
            }
        }

        Ok(())
    }

    /// Broadcasts a `WM_SETTINGCHANGE` message to all top-level windows, with `param` naming
    /// the setting that changed (e.g. `"ImmersiveColorSet"`), so listeners refresh immediately
    /// instead of waiting to notice the underlying registry change on their own.
    pub fn broadcast_setting_change(param: &str) {
        let param = WindowsString::from(param);
        unsafe {
            let _ = SendNotifyMessageW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(param.as_pcwstr().0 as isize),
            );
        }
    }

    /// Recomputes the environment block that a freshly logged-on user would have (machine +
    /// user registry variables, correctly expanded and merged, plus the variables Windows
    /// computes dynamically and never stores in the registry, e.g. `USERNAME`, `SESSIONNAME`,
    /// `PSModulePath`) and applies the diff to the current process, so that processes spawned
    /// afterwards (which inherit this process' environment block) see up to date values
    /// instead of the ones that were inherited when this process was started.
    ///
    /// This mimics what `explorer.exe` does when it receives a `WM_SETTINGCHANGE` message,
    /// since Win32 APIs like `ShellExecuteExW`/`CreateProcessW` don't offer a "use fresh
    /// environment" flag and otherwise always inherit the caller's environment block. It uses
    /// the same `CreateEnvironmentBlock` API Windows itself uses to build a logon environment,
    /// instead of hand-rolling registry reads, so variable expansion order and inclusion of
    /// non-registry variables match what the OS would actually produce.
    pub fn refresh_environment_variables() {
        use windows::Win32::System::Environment::{
            CreateEnvironmentBlock, DestroyEnvironmentBlock,
        };

        let Ok(token) = Self::open_current_process_token() else {
            log::warn!("refresh_environment_variables: failed to open current process token");
            return;
        };

        let mut block: *mut c_void = std::ptr::null_mut();
        let new_vars = unsafe {
            if let Err(err) = CreateEnvironmentBlock(&mut block, Some(*token), false) {
                log::warn!("refresh_environment_variables: CreateEnvironmentBlock failed: {err}");
                return;
            }
            let vars = Self::parse_environment_block(block as *const u16);
            if let Err(err) = DestroyEnvironmentBlock(block) {
                log::warn!("refresh_environment_variables: DestroyEnvironmentBlock failed: {err}");
            }
            vars
        };

        let new_keys: HashSet<String> = new_vars
            .keys()
            .map(|name| name.to_ascii_uppercase())
            .collect();

        for (name, value) in &new_vars {
            unsafe { std::env::set_var(name, value) };
        }

        for (name, _) in std::env::vars() {
            if !new_keys.contains(&name.to_ascii_uppercase()) {
                unsafe { std::env::remove_var(name) };
            }
        }
    }

    /// Parses a double-null-terminated block of `NAME=VALUE\0` wide strings, as returned by
    /// `CreateEnvironmentBlock`, into a name/value map.
    unsafe fn parse_environment_block(mut ptr: *const u16) -> HashMap<String, String> {
        let mut vars = HashMap::new();
        unsafe {
            loop {
                let mut len = 0usize;
                while *ptr.add(len) != 0 {
                    len += 1;
                }
                if len == 0 {
                    break;
                }
                let entry = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                if let Some((name, value)) = entry.split_once('=')
                    && !name.is_empty()
                {
                    vars.insert(name.to_string(), value.to_string());
                }
                ptr = ptr.add(len + 1);
            }
        }
        vars
    }

    pub fn execute(
        program: String,
        args: Option<String>,
        working_dir: Option<PathBuf>,
        elevated: bool,
    ) -> Result<()> {
        log::trace!("Running: {program:?} with args: {args:?} in working dir: {working_dir:?}");
        // The app is launched by explorer (or by us as fallback), which doesn't own the
        // foreground, so Windows' foreground lock would open it behind the focused window.
        // Hand our foreground rights to whoever claims them next; this only succeeds while we
        // hold them (e.g. right after a click on the dock or another widget), so failure is fine.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        match Self::shell_execute_through_explorer(&program, &args, &working_dir, elevated) {
            Ok(()) => return Ok(()),
            Err(err) => log::error!("Failed to execute through explorer, falling back: {err}"),
        }
        Self::shell_execute(program, args, working_dir, elevated)
    }

    /// Runs `ShellExecute` inside explorer.exe (via the desktop's `IShellDispatch2`), so the
    /// spawned process is a child of explorer instead of ours: it doesn't inherit our console,
    /// environment, elevation, or job objects. Note: this is asynchronous, launch errors
    /// (e.g. file not found) are reported by explorer to the user, not to us.
    fn shell_execute_through_explorer(
        program: &str,
        args: &Option<String>,
        working_dir: &Option<PathBuf>,
        elevated: bool,
    ) -> Result<()> {
        Com::run_with_context(|| unsafe {
            let shell_windows: IShellWindows = Com::create_instance(&ShellWindows)?;

            let mut hwnd = 0;
            let desktop = shell_windows.FindWindowSW(
                &VARIANT::from(CSIDL_DESKTOP as i32),
                &VARIANT::default(),
                SWC_DESKTOP,
                &mut hwnd,
                SWFO_NEEDDISPATCH,
            )?;

            let service_provider: IServiceProvider = desktop.cast()?;
            let browser: IShellBrowser = service_provider.QueryService(&SID_STopLevelBrowser)?;
            let view = browser.QueryActiveShellView()?;
            // the background object is only handed out as IDispatch, asking directly for
            // IShellFolderViewDual fails with E_NOINTERFACE
            let folder_view: IShellFolderViewDual =
                view.GetItemObject::<IDispatch>(SVGIO_BACKGROUND)?.cast()?;
            let shell: IShellDispatch2 = folder_view.Application()?.cast()?;

            let as_variant = |value: Option<String>| match value {
                Some(value) => VARIANT::from(BSTR::from(value)),
                None => VARIANT::default(),
            };

            shell.ShellExecute(
                &BSTR::from(program),
                &as_variant(args.clone()),
                &as_variant(
                    working_dir
                        .as_ref()
                        .map(|d| d.to_string_lossy().to_string()),
                ),
                &as_variant(elevated.then(|| "runas".to_string())),
                &VARIANT::from(SW_SHOWNORMAL.0),
            )?;
            Ok(())
        })
    }

    fn shell_execute(
        program: String,
        args: Option<String>,
        working_dir: Option<PathBuf>,
        elevated: bool,
    ) -> Result<()> {
        Self::refresh_environment_variables();

        let program = WindowsString::from_str(&program);
        let args = args.map(WindowsString::from);
        let working_dir = working_dir.map(WindowsString::from);

        let runas = WindowsString::from_str("runas");

        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as _,
            nShow: SW_SHOWNORMAL.0,
            lpFile: program.as_pcwstr(),
            lpParameters: match &args {
                Some(args) => args.as_pcwstr(),
                None => PCWSTR::null(),
            },
            lpDirectory: match &working_dir {
                Some(working_dir) => working_dir.as_pcwstr(),
                None => PCWSTR::null(),
            },
            lpVerb: match elevated {
                true => runas.as_pcwstr(),
                false => PCWSTR::null(),
            },
            ..Default::default()
        };

        unsafe { ShellExecuteExW(&mut info)? };
        Ok(())
    }
}
