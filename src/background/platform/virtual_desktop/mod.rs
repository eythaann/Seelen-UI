#[cfg(windows)]
mod windows;

#[cfg(windows)]
use self::windows as imp;

use crate::error::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeVirtualDesktop {
    pub id: String,
    pub name: Option<String>,
    pub is_current: bool,
}

/// Handle keeping the OS virtual desktop change watcher active until dropped.
pub struct NativeVirtualDesktopWatcher {
    _inner: imp::NativeVirtualDesktopWatcher,
}

/// Lists the OS virtual desktops in order, marking the active one with `is_current`.
pub fn list_native_virtual_desktops() -> Result<Vec<NativeVirtualDesktop>> {
    imp::list_native_virtual_desktops()
}

/// Watches OS virtual desktop registry changes and invokes `on_change` (debounced) on a
/// background thread.
pub fn watch_native_virtual_desktops<F>(on_change: F) -> Result<NativeVirtualDesktopWatcher>
where
    F: Fn() + Send + Sync + 'static,
{
    imp::watch_native_virtual_desktops(on_change)
        .map(|_inner| NativeVirtualDesktopWatcher { _inner })
}
