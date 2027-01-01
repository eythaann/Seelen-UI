//! Global cursor position and primary input modality.

#[cfg(windows)]
mod windows;

#[cfg(windows)]
use self::windows as imp;

use seelen_core::Point;

use crate::error::Result;

pub const TOUCH_PRIMARY_CHANGED_EVENT: &str = "internal::touch-primary-changed";
pub const TOUCH_PRIMARY_REQUEST_EVENT: &str = "internal::touch-primary-request";

/// Current position of the cursor on the virtual desktop.
pub fn position() -> Result<Point> {
    imp::position()
}

/// Whether touch is currently the primary input (touch digitizer present without mouse hardware).
pub fn is_touch_primary() -> bool {
    imp::is_touch_primary()
}

/// Starts tracking the cursor and primary input modality, notifying webviews on changes.
pub fn start_tracking() {
    imp::start_tracking();
}
