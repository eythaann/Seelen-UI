use slu_utils::windows::WindowsString;
use std::sync::{
    LazyLock,
    atomic::{AtomicIsize, AtomicU32, Ordering},
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::{
        DataExchange::AddClipboardFormatListener,
        Power::RegisterSuspendResumeNotification,
        RemoteDesktop::{NOTIFY_FOR_ALL_SESSIONS, WTSRegisterSessionNotification},
    },
    UI::{
        Shell::{
            Common::ITEMIDLIST, SHCNRF_SOURCE, SHChangeNotifyEntry, SHChangeNotifyRegister,
            SHGetSpecialFolderLocation,
        },
        WindowsAndMessaging::{
            ChangeWindowMessageFilterEx, CreateWindowExW, DEVICE_NOTIFY_WINDOW_HANDLE,
            DefWindowProcW, DispatchMessageW, GetMessageW, MSG, MSGFLT_ALLOW, PostQuitMessage,
            RegisterClassW, RegisterShellHookWindow, RegisterWindowMessageW, TranslateMessage,
            WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLIPBOARDUPDATE, WM_DESTROY,
            WM_WTSSESSION_CHANGE, WNDCLASSW, WTS_SESSION_LOCK, WTS_SESSION_UNLOCK,
        },
    },
};

use crate::{
    error::{Result, ResultLogExt, WindowsResultExt},
    event_manager,
    platform::session,
    utils::spawn_named_thread,
    widgets::manager::WIDGET_MANAGER,
};

use super::WindowsApi;

pub static WM_SHELLHOOKMESSAGE: AtomicU32 = AtomicU32::new(u32::MAX);
// pub const HSHELL_FULLSCREEN_ENTER: u32 = 53;
// pub const HSHELL_FULLSCREEN_EXIT: u32 = 54;

pub static BACKGROUND_HWND: AtomicIsize = AtomicIsize::new(0);
pub static TASKBAR_CREATED: LazyLock<u32> =
    LazyLock::new(|| unsafe { RegisterWindowMessageW(windows_core::w!("TaskbarCreated")) });

/// Window message sent to the background window when the recycle bin state changes.
pub const WM_TRASH_BIN_NOTIFY: u32 = WM_APP + 100;

/// CSIDL for the Recycle Bin virtual folder.
const CSIDL_BITBUCKET: i32 = 0x000a;
/// SHCNRF_ShellLevel
const SHCNRF_SHELL_LEVEL: SHCNRF_SOURCE = SHCNRF_SOURCE(0x0002);
/// SHCNE_ALLEVENTS
const SHCNE_ALL_EVENTS: i32 = 0x7FFFFFFF_u32 as i32;

pub struct BgWindowProc {}

event_manager!(BgWindowProc, (u32, usize, isize));

impl BgWindowProc {
    /// will lock until the window is closed
    unsafe fn _create_background_window(done: &crossbeam_channel::Sender<()>) -> Result<()> {
        unsafe {
            let title = WindowsString::from("Seelen UI Background Window");
            let class = WindowsString::from("SeelenBackgroundWindow");

            let h_module = WindowsApi::module_handle_w()?;

            let wnd_class = WNDCLASSW {
                lpfnWndProc: Some(Self::window_proc),
                hInstance: h_module.into(),
                lpszClassName: class.as_pcwstr(),
                ..Default::default()
            };

            RegisterClassW(&wnd_class);

            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                class.as_pcwstr(),
                title.as_pcwstr(),
                WINDOW_STYLE::default(),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(wnd_class.hInstance),
                None,
            )?;

            let handle: isize = hwnd.0 as isize;
            BACKGROUND_HWND.store(handle, Ordering::Relaxed);

            // register window to recieve shell events
            {
                RegisterShellHookWindow(hwnd).ok().filter_fake_error()?;
                let msg = WindowsString::from("SHELLHOOK");
                WM_SHELLHOOKMESSAGE
                    .store(RegisterWindowMessageW(msg.as_pcwstr()), Ordering::Relaxed);
            }

            // https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registersuspendresumenotification
            let _resume_suspend_handle =
                RegisterSuspendResumeNotification(hwnd.into(), DEVICE_NOTIFY_WINDOW_HANDLE)?;

            // Register for session change notifications (lock/unlock, user switch, etc.)
            // This is critical for pausing background threads when session is not interactive
            WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_ALL_SESSIONS)?;

            // Register to receive WM_CLIPBOARDUPDATE whenever the clipboard content
            // changes. This is the reliable, package-identity-independent way to detect
            // clipboard changes; the WinRT `Clipboard.ContentChanged` event does not
            // fire for unpackaged Win32 apps like this one.
            //
            // If this process ever runs elevated, UIPI blocks WM_CLIPBOARDUPDATE from
            // lower-integrity processes (e.g. a normal copy in Notepad) unless we
            // explicitly allow it through the message filter.
            match AddClipboardFormatListener(hwnd) {
                Ok(()) => log::debug!("[event_window] registered clipboard format listener"),
                Err(e) => log::error!("[event_window] AddClipboardFormatListener failed: {e}"),
            }
            ChangeWindowMessageFilterEx(hwnd, WM_CLIPBOARDUPDATE, MSGFLT_ALLOW, None).log_error();

            // Explorer broadcasts TaskbarCreated when it restarts, and it normally runs
            // unelevated even when Seelen is elevated, so UIPI must let it through.
            if *TASKBAR_CREATED != 0 {
                ChangeWindowMessageFilterEx(hwnd, *TASKBAR_CREATED, MSGFLT_ALLOW, None).log_error();
            }

            // Register for shell change notifications so that WM_TRASH_BIN_NOTIFY is sent
            // to the background window whenever the recycle bin contents change.
            register_shell_notifications(hwnd);

            done.send(())?;
            let mut msg = MSG::default();

            // GetMessageW will run until PostQuitMessage(0) is called
            while GetMessageW(&mut msg, Some(hwnd), 0, 0).into() {
                // The return value only tells whether a character message was posted, it is not an
                // error: `FALSE` + a stale last error (left by any call on this thread) used to
                // end this loop, silently killing every background window event.
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            Ok(())
        }
    }

    fn refresh_interactive_state() {
        let my_session = slu_ipc::app::current_session_id().unwrap_or(u32::MAX);
        // `None` when no session is attached to the physical console
        let console_session = slu_ipc::app::current_interactive_session_id();
        // the session's own state, so Remote Desktop sessions count as interactive too
        let connect_state = session::connect_state()
            .inspect_err(|e| log::warn!("Failed to get the session connect state: {e}"))
            .ok();

        let is_interactive = session::resolve_interactive(
            connect_state,
            console_session == Some(my_session),
            session::is_locked(),
        );

        log::info!(
            "Console session: {console_session:?}, my session: {my_session}, connect state: {connect_state:?}, is interactive: {is_interactive}"
        );

        let previous = session::set_interactive(is_interactive);
        if !previous && is_interactive {
            // reload all pods webviews on session resume
            std::thread::spawn(move || {
                WIDGET_MANAGER.deployments.for_each(|(_, deployment)| {
                    deployment.pods.for_each(|(_, pod)| {
                        pod.soft_restart();
                    });
                });
            });
        }
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        msg: u32,
        w_param: WPARAM,
        l_param: LPARAM,
    ) -> LRESULT {
        unsafe {
            if msg == WM_DESTROY {
                PostQuitMessage(0);
                return LRESULT(0);
            }

            // Handle session change notifications to pause background processing
            // when the session is locked or user switches
            if msg == WM_WTSSESSION_CHANGE {
                log::trace!(
                    "Session change event received: w_param={}, l_param={}",
                    w_param.0,
                    l_param.0
                );

                match w_param.0 as u32 {
                    WTS_SESSION_LOCK
                        if l_param.0 as u32
                            == slu_ipc::app::current_session_id().unwrap_or(u32::MAX) =>
                    {
                        session::set_locked(true);
                        log::info!("Session locked");
                    }
                    WTS_SESSION_UNLOCK
                        if l_param.0 as u32
                            == slu_ipc::app::current_session_id().unwrap_or(u32::MAX) =>
                    {
                        session::set_locked(false);
                        log::info!("Session unlocked");
                    }
                    _ => {}
                }

                Self::refresh_interactive_state();
            }

            Self::send((msg, w_param.0, l_param.0));
            DefWindowProcW(hwnd, msg, w_param, l_param)
        }
    }
}

/// Registers shell change notifications for the Recycle Bin on the background window.
/// When the recycle bin contents change, Windows sends `WM_TRASH_BIN_NOTIFY` to `hwnd`,
/// which is then broadcast to all `subscribe_to_background_window` subscribers.
unsafe fn register_shell_notifications(hwnd: HWND) {
    unsafe {
        let pidl: *mut ITEMIDLIST =
            SHGetSpecialFolderLocation(None, CSIDL_BITBUCKET).unwrap_or(std::ptr::null_mut());

        let entry = SHChangeNotifyEntry {
            pidl,
            fRecursive: true.into(),
        };

        SHChangeNotifyRegister(
            hwnd,
            SHCNRF_SHELL_LEVEL,
            SHCNE_ALL_EVENTS,
            WM_TRASH_BIN_NOTIFY,
            1,
            &entry,
        );
    }
}

/// the objective with this window is having a thread that will receive window events
/// and propagate them across the application (common events are keyboard, power, display, etc)
pub fn create_background_window() -> Result<()> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    spawn_named_thread("Background Window", move || {
        log::trace!("Creating background window...");
        unsafe { BgWindowProc::_create_background_window(&tx) }.log_error();
    });
    rx.recv()?;
    log::trace!("Background window created");
    Ok(())
}

pub fn subscribe_to_background_window<F>(callback: F)
where
    F: Fn(u32, usize, isize) -> Result<()> + Send + Sync + 'static,
{
    BgWindowProc::subscribe(move |arg| {
        callback(arg.0, arg.1, arg.2).log_error();
    });
}
