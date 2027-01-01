//! Global cursor position and primary input modality.

#[cfg(windows)]
mod windows;

#[cfg(windows)]
use self::windows as imp;

use seelen_core::Point;

use crate::error::Result;

/// Current position of the cursor on the virtual desktop.
pub fn position() -> Result<Point> {
    imp::position()
}

/// Whether touch is currently the primary input.
pub fn is_touch_primary() -> bool {
    imp::is_touch_primary()
}

/// Starts tracking the cursor and primary input modality, notifying webviews on changes.
pub fn start_tracking() {
    imp::start_tracking();
}

impl crate::tauri_handlers::Handlers {
    pub fn is_touch_primary() -> bool {
        is_touch_primary()
    }
}
