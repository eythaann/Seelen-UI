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

/// Lists the OS virtual desktops in order, marking the active one with `is_current`.
pub fn list_native_virtual_desktops() -> Result<Vec<NativeVirtualDesktop>> {
    imp::list_native_virtual_desktops()
}
