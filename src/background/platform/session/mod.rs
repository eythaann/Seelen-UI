//! State of the OS user session the app runs in (not to be confused with `crate::session`,
//! which is the Seelen UI session).

#[cfg(windows)]
mod windows;

#[cfg(windows)]
use self::windows as imp;

use std::sync::{
    LazyLock,
    atomic::{AtomicBool, Ordering},
};

use crate::error::Result;

/// Whether the session is interactive (not locked nor switched to another user).
static IS_INTERACTIVE: AtomicBool = AtomicBool::new(true);
/// Whether the session is locked (lock screen shown).
static IS_LOCKED: AtomicBool = AtomicBool::new(false);

/// Connection state of the OS session the app runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectState {
    /// A user is attached to the session, on the physical console or through Remote Desktop.
    Active,
    /// No user is attached: another session took the console (fast user switching) or the
    /// Remote Desktop client disconnected.
    Disconnected,
    /// Any other, transitional, state (connecting, resetting, etc.).
    Other,
}

/// Whether the session is interactive (not locked nor switched to another user).
/// Background threads and event processing should pause while it isn't.
#[inline]
pub fn is_interactive() -> bool {
    IS_INTERACTIVE.load(Ordering::Acquire)
}

/// Updates the interactive state, returning the previous one. Only called by the native layer
/// that listens to the OS session notifications.
#[inline]
pub fn set_interactive(interactive: bool) -> bool {
    IS_INTERACTIVE.swap(interactive, Ordering::AcqRel)
}

/// Whether the session is locked (lock screen shown). A locked session is never interactive.
#[inline]
pub fn is_locked() -> bool {
    IS_LOCKED.load(Ordering::Acquire)
}

/// Updates the locked state. Only called by the native layer that listens to the OS session
/// notifications.
#[inline]
pub fn set_locked(locked: bool) {
    IS_LOCKED.store(locked, Ordering::Release);
}

/// Current connection state of the OS session the app runs in.
pub fn connect_state() -> Result<ConnectState> {
    imp::connect_state()
}

/// Whether the session is interactive, given its connection state (`None` if it couldn't be
/// read), whether it is the session attached to the physical console and whether it is locked.
///
/// The session's own connection state is the source of truth, as it is active both on the
/// physical console and inside a Remote Desktop connection. Comparing against the console
/// session alone treats a Remote Desktop session as switched away, pausing the whole app while
/// the user is connected. The console check is only kept as fallback.
pub fn resolve_interactive(
    connect_state: Option<ConnectState>,
    is_console_session: bool,
    locked: bool,
) -> bool {
    if locked {
        return false;
    }
    match connect_state {
        Some(state) => state == ConnectState::Active,
        None => is_console_session,
    }
}

/// Identifier of the current OS logon session. Stable while the user stays logged in (app
/// restarts included) and different after a log off or a reboot, so it scopes the data that
/// must only survive app restarts.
pub fn logon_key() -> Result<String> {
    static KEY: LazyLock<std::result::Result<String, String>> =
        LazyLock::new(|| imp::logon_key().map_err(|e| e.to_string()));
    Ok(KEY.clone()?)
}

#[cfg(test)]
mod tests {
    use super::{ConnectState, resolve_interactive};

    #[test]
    fn local_console_session_is_interactive() {
        assert!(resolve_interactive(Some(ConnectState::Active), true, false));
    }

    #[test]
    fn remote_desktop_session_is_interactive() {
        // the console belongs to another session while connected through Remote Desktop
        assert!(resolve_interactive(
            Some(ConnectState::Active),
            false,
            false
        ));
    }

    #[test]
    fn locked_session_is_not_interactive() {
        assert!(!resolve_interactive(Some(ConnectState::Active), true, true));
        assert!(!resolve_interactive(
            Some(ConnectState::Active),
            false,
            true
        ));
        assert!(!resolve_interactive(None, true, true));
    }

    #[test]
    fn disconnected_session_is_not_interactive() {
        // Remote Desktop client disconnected, or another user switched in on the console
        assert!(!resolve_interactive(
            Some(ConnectState::Disconnected),
            false,
            false
        ));
    }

    #[test]
    fn transitional_session_is_not_interactive() {
        assert!(!resolve_interactive(
            Some(ConnectState::Other),
            false,
            false
        ));
    }

    #[test]
    fn unknown_state_falls_back_to_the_console_session() {
        assert!(resolve_interactive(None, true, false));
        assert!(!resolve_interactive(None, false, false));
    }
}
