//! Native system notification shown when a seasonal event becomes active.
//!
//! OS-agnostic infrastructure: the actual delivery is delegated to a per-OS implementation of
//! [`NotificationSystem`], selected through the [`Platform`] alias, exactly like the rest of the
//! backend's OS-specific pieces.

#[cfg(windows)]
mod windows;

mod domain;

pub use domain::NativeNotification;
use domain::NotificationSystem;

#[cfg(windows)]
type Platform = windows::WindowsNotifier;

impl NativeNotification {
    /// Shows this notification using the current OS implementation.
    pub fn show(&self) -> crate::error::Result<()> {
        Platform::show(self)
    }
}
