//! Pins and unpins Jump List destinations through the undocumented `IAutomaticDestinationList` of
//! `windows.storage.dll`, the interface the taskbar itself uses: there is no public Win32/WinRT API
//! to pin a destination of another app.
//!
//! Layout taken from Open-Shell (`JumpLists.cpp`). Only `Initialize` and `PinItem` are called, the
//! methods in between are declared just to keep `PinItem` in its vtable slot.

use std::ffi::c_void;

use slu_utils::windows::{Com, WindowsString};
use windows::core::{GUID, HRESULT, IUnknown, IUnknown_Vtbl, Interface, PCWSTR, interface};

use crate::error::Result;

const CLSID_AUTOMATIC_DESTINATION_LIST: GUID =
    GUID::from_u128(0xf0ae1542_f497_484b_a175_a20db09144ba);
/// `PinItem` index that appends the item to the pinned list.
const PIN_AT_END: i32 = -1;
/// `PinItem` index that unpins the item.
const UNPIN: i32 = -2;

/// The Automatic Jump List of an app, opened for pinning.
pub enum AutomaticDestinationList {
    /// Windows 7 / 8 interface, still exposed by some Windows 10+ builds.
    Legacy(IAutomaticDestinationList),
    /// Windows 10 (build 10547+) interface.
    Win10(IAutomaticDestinationList10b),
}

impl AutomaticDestinationList {
    pub fn open(app_id: &str) -> Result<Self> {
        let unknown: IUnknown = Com::create_instance(&CLSID_AUTOMATIC_DESTINATION_LIST)?;
        let app_id = WindowsString::from_str(app_id);
        let (app_id, none) = (app_id.as_pcwstr(), PCWSTR::null());

        if let Ok(list) = unknown.cast::<IAutomaticDestinationList>() {
            unsafe { list.initialize(app_id, none, none) }.ok()?;
            return Ok(Self::Legacy(list));
        }
        let list = unknown.cast::<IAutomaticDestinationList10b>()?;
        unsafe { list.initialize(app_id, none, none) }.ok()?;
        Ok(Self::Win10(list))
    }

    /// `destination` must be an object of this list (as returned by the shell).
    pub fn set_pinned(&self, destination: &IUnknown, pinned: bool) -> Result<()> {
        let index = if pinned { PIN_AT_END } else { UNPIN };
        let item = destination.as_raw();
        match self {
            Self::Legacy(list) => unsafe { list.pin_item(item, index) }.ok()?,
            Self::Win10(list) => unsafe { list.pin_item(item, index) }.ok()?,
        }
        Ok(())
    }
}

#[interface("BC10DCE3-62F2-4BC6-AF37-DB46ED7873C4")]
pub unsafe trait IAutomaticDestinationList: IUnknown {
    pub unsafe fn initialize(&self, app_id: PCWSTR, lnk_path: PCWSTR, unknown: PCWSTR) -> HRESULT;
    pub unsafe fn has_list(&self) -> HRESULT;
    pub unsafe fn get_list(&self) -> HRESULT;
    pub unsafe fn add_usage_point(&self) -> HRESULT;
    pub unsafe fn pin_item(&self, item: *mut c_void, pin_index: i32) -> HRESULT;
}

/// Same slots as [`IAutomaticDestinationList`] up to `pin_item` (only `GetList` gained a parameter).
#[interface("E9C5EF8D-FD41-4F72-BA87-EB03BAD5817C")]
pub unsafe trait IAutomaticDestinationList10b: IUnknown {
    pub unsafe fn initialize(&self, app_id: PCWSTR, lnk_path: PCWSTR, unknown: PCWSTR) -> HRESULT;
    pub unsafe fn has_list(&self) -> HRESULT;
    pub unsafe fn get_list(&self) -> HRESULT;
    pub unsafe fn add_usage_point(&self) -> HRESULT;
    pub unsafe fn pin_item(&self, item: *mut c_void, pin_index: i32) -> HRESULT;
}
