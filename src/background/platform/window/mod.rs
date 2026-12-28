#[cfg(windows)]
mod windows;

#[cfg(windows)]
use self::windows as imp;

use std::{
    fmt::{Debug, Display},
    hash::{Hash, Hasher},
    path::PathBuf,
    sync::{
        LazyLock,
        atomic::{AtomicIsize, Ordering},
    },
    time::Duration,
};

use seelen_core::{
    rect::Rect,
    system_state::{FocusedApp, MonitorId, UserAppWindow, WindowHandle, WindowIdentity, ZOrder},
};

use crate::{error::Result, get_tokio_handle, utils::lock_free::TracedMutex};

use super::{monitor::Monitor, process::Process};

/// Shared with the service (`SvcAction`), so it lives in core.
pub use seelen_core::system_state::WindowState;

#[cfg(windows)]
pub use self::windows::WindowsWindowExt;

static DRAGGING_WINDOW: AtomicIsize = AtomicIsize::new(0);
static LAST_DRAGGED_WINDOW: AtomicIsize = AtomicIsize::new(0);
static RECT_BEFORE_DRAG: LazyLock<TracedMutex<Option<Rect>>> =
    LazyLock::new(|| TracedMutex::new(None));

/// Windows with a restore queued by [`Window::activate`] that they didn't process yet.
/// By identity, so a new window that reuses the handle of a closed one is not taken as restoring.
static RESTORING_WINDOWS: LazyLock<scc::HashSet<WindowIdentity>> = LazyLock::new(scc::HashSet::new);
const RESTORE_CHECK_INTERVAL: Duration = Duration::from_millis(20);
const RESTORE_CHECKS: u32 = 50;

/// A native top-level or child window of any application.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Window(imp::NativeWindow);

impl Window {
    pub fn get_foregrounded() -> Self {
        Self(imp::NativeWindow::get_foregrounded())
    }

    /// All the top-level windows, in z-order (topmost first).
    pub fn enumerate() -> Result<Vec<Self>> {
        Ok(imp::NativeWindow::enumerate()?
            .into_iter()
            .map(Self)
            .collect())
    }

    /// Native handle, enough to identify the window at runtime. Never persist it nor keep it for
    /// async/security sensitive work, use [`Window::id`] for those (see [`WindowHandle`]).
    #[inline]
    pub fn handle(&self) -> WindowHandle {
        self.0.handle()
    }

    /// Identity that stays unique across Seelen restarts and reboots, unlike [`Window::handle`]
    /// whose value can be reused by the OS once the window is destroyed. Use it for persisted,
    /// async or security sensitive data; at runtime prefer the cheaper [`Window::handle`].
    ///
    /// Only meaningful for live windows: a destroyed window has no process to identify it with, so
    /// only its handle is returned.
    pub fn id(&self) -> WindowIdentity {
        let hwnd = self.handle();
        let pid = self.process_id();
        if pid == 0 {
            return WindowIdentity::from_handle(hwnd);
        }
        WindowIdentity {
            handle: hwnd,
            pid,
            process_created_at: self.process().created_at().unwrap_or(0),
        }
    }

    pub fn is_electron(&self) -> bool {
        self.0.is_electron()
    }

    pub fn title(&self) -> String {
        self.0.title()
    }

    pub fn class(&self) -> String {
        self.0.class()
    }

    pub fn process_id(&self) -> u32 {
        self.0.process_id()
    }

    pub fn process(&self) -> Process {
        Process::from_id(self.process_id())
    }

    pub fn exe_path(&self) -> Result<PathBuf> {
        self.process().exe_path()
    }

    pub fn app_display_name(&self) -> Result<String> {
        self.0.app_display_name()
    }

    pub fn outer_rect(&self) -> Result<Rect> {
        self.0.outer_rect()
    }

    pub fn inner_rect(&self) -> Result<Rect> {
        self.0.inner_rect()
    }

    pub fn parent(&self) -> Option<Self> {
        self.0.parent().map(Self)
    }

    pub fn owner(&self) -> Option<Self> {
        self.0.owner().map(Self)
    }

    pub fn children(&self) -> Result<Vec<Self>> {
        Ok(self.0.children()?.into_iter().map(Self).collect())
    }

    pub fn monitor(&self) -> Monitor {
        self.0.monitor()
    }

    pub fn monitor_id(&self) -> MonitorId {
        self.monitor()
            .stable_id()
            .unwrap_or_else(|_| MonitorId("null".to_string()))
    }

    pub fn snapshot(&self) -> UserAppWindow {
        self.0.snapshot()
    }

    pub fn focused_app_snapshot(&self) -> FocusedApp {
        self.0.focused_app_snapshot()
    }

    /// false if the window was already destroyed.
    pub fn is_window(&self) -> bool {
        self.0.is_window()
    }

    pub fn is_visible(&self) -> bool {
        self.0.is_visible()
    }

    pub fn is_minimized(&self) -> bool {
        self.0.is_minimized()
    }

    pub fn is_maximized(&self) -> bool {
        self.0.is_maximized()
    }

    /// Hidden by the compositor while still being visible for the window system
    /// (e.g. windows of other virtual desktops or suspended apps).
    pub fn is_cloaked(&self) -> bool {
        self.0.is_cloaked()
    }

    pub fn is_focused(&self) -> bool {
        self.0.is_focused()
    }

    /// Ignores the desktop and Seelen UI widgets.
    pub fn is_fullscreen(&self) -> bool {
        self.0.is_fullscreen()
    }

    /// Windows that are part of the desktop shell (the wallpaper and desktop icons surface).
    pub fn is_desktop(&self) -> bool {
        self.0.is_desktop()
    }

    /// read inner called doc for more info
    pub fn is_interactable_and_not_hidden(&self) -> bool {
        imp::is_interactable_window(self)
    }

    pub fn set_state(&self, state: WindowState) -> Result<()> {
        self.0.set_state(state)
    }

    /// Like [`Window::set_state`] but without waiting for the window to process it.
    pub fn set_state_async(&self, state: WindowState) -> Result<()> {
        if state == WindowState::Minimized {
            // minimized again before being restored, so the next activation has to restore it
            RESTORING_WINDOWS.remove_sync(&self.id());
        }
        self.0.set_state_async(state)
    }

    /// Moves and resizes the window without changing its z-order nor activating it.
    pub fn set_rect(&self, rect: &Rect) -> Result<()> {
        self.0.set_rect(rect)
    }

    /// Changes the z-order of the window without moving nor activating it.
    pub fn set_z_order(&self, order: ZOrder) -> Result<()> {
        self.0.set_z_order(order)
    }

    /// Places the window just below `other` in the z-order, without activating it.
    pub fn place_below(&self, other: &Window) -> Result<()> {
        self.0.place_below(&other.0)
    }

    /// Asks the window to close, as if the user clicked its close button.
    pub fn close(&self) -> Result<()> {
        self.0.close()
    }

    /// The user can resize the window by dragging its borders.
    pub fn is_resizable(&self) -> bool {
        self.0.is_resizable()
    }

    /// The window stays above every window that is not always on top.
    pub fn is_always_on_top(&self) -> bool {
        self.0.is_always_on_top()
    }

    /// UAC prompt waiting on the taskbar, unminimizing it opens the prompt.
    pub fn is_uac_prompt(&self) -> bool {
        self.0.is_uac_prompt()
    }

    pub fn unminimize(&self) -> Result<()> {
        if self.is_minimized() {
            self.0.unminimize()?;
        }
        Ok(())
    }

    pub fn focus(&self) -> Result<()> {
        if self.is_minimized() {
            return Ok(());
        }
        self.0.focus()
    }

    /// Brings the window picked by the user to the front, restoring it if minimized.
    ///
    /// The restore is queued instead of awaited, so a hung window can't block the caller. The focus
    /// is requested without waiting for it, while Seelen still has the foreground rights of the click.
    pub fn activate(&self) -> Result<()> {
        if !self.is_minimized() {
            return self.0.focus();
        }
        if self.is_uac_prompt() {
            return self.0.unminimize();
        }

        // Not queued twice while pending: a restore on an already restored window unmaximizes it.
        let id = self.id();
        if RESTORING_WINDOWS.insert_sync(id).is_ok() {
            if let Err(err) = self.0.set_state_async(WindowState::Restored) {
                RESTORING_WINDOWS.remove_sync(&id);
                return Err(err);
            }
            get_tokio_handle().spawn(self.watch_restore(id));
        }
        self.0.focus()
    }

    /// Only reports a window that ignores the restore. It is not sent again, as a late window would
    /// process both, and it could undo a minimize requested meanwhile.
    async fn watch_restore(self, id: WindowIdentity) {
        for _ in 0..RESTORE_CHECKS {
            tokio::time::sleep(RESTORE_CHECK_INTERVAL).await;
            if !RESTORING_WINDOWS.contains_sync(&id) {
                return;
            }
            // closed (its handle may belong to another window by now) or already restored
            if self.id() != id || !self.is_minimized() {
                RESTORING_WINDOWS.remove_sync(&id);
                return;
            }
        }
        RESTORING_WINDOWS.remove_sync(&id);
        log::warn!("Window still minimized after requesting its restore: {self:?}");
    }

    pub fn is_dragging(&self) -> bool {
        DRAGGING_WINDOW.load(Ordering::SeqCst) == self.handle()
    }

    pub fn is_last_dragged(&self) -> bool {
        LAST_DRAGGED_WINDOW.load(Ordering::SeqCst) == self.handle()
    }

    pub fn set_dragging(&self, dragging: bool) {
        if dragging {
            DRAGGING_WINDOW.store(self.handle(), Ordering::SeqCst);
            LAST_DRAGGED_WINDOW.store(self.handle(), Ordering::SeqCst);
            *RECT_BEFORE_DRAG.lock() = self.inner_rect().ok();
        } else {
            DRAGGING_WINDOW.store(0, Ordering::SeqCst);
            // the rect is not cleaned up, so it can still be used on drag end
        }
    }

    /// if dragging returns the rect of the window before dragging
    /// otherwise returns the current rect
    pub fn get_rect_before_dragging(&self) -> Result<Rect> {
        if self.is_dragging() || self.is_last_dragged() {
            let guard = RECT_BEFORE_DRAG.lock();
            if let Some(rect) = guard.as_ref() {
                return Ok(rect.clone());
            }
        }
        self.inner_rect()
    }
}

/// Restores a window from a value previously returned by [`Window::handle`].
impl From<WindowHandle> for Window {
    fn from(handle: WindowHandle) -> Self {
        Self(imp::NativeWindow::from(handle))
    }
}

/// Resolves an identity (e.g. received from a widget or loaded from disk), failing if the window
/// was destroyed or its handle now belongs to another window. Handle-only identities (sent or
/// stored by older versions) can't be validated and are trusted.
///
/// There is no infallible conversion on purpose: for a trusted identity of a live window (e.g. one
/// tracked by Seelen) use its handle instead, `Window::from(identity.hwnd)`.
impl TryFrom<&WindowIdentity> for Window {
    type Error = crate::error::AppError;

    fn try_from(identity: &WindowIdentity) -> Result<Self> {
        let window = Self::from(identity.handle);
        if !window.is_window() {
            return Err("the window no longer exists".into());
        }
        if !identity.is_handle_only() && window.id() != *identity {
            return Err("the window handle now belongs to another window".into());
        }
        Ok(window)
    }
}

impl Hash for Window {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.handle().hash(state);
    }
}

impl Debug for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        Debug::fmt(&self.0, f)
    }
}

impl Display for Window {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        Display::fmt(&self.0, f)
    }
}
