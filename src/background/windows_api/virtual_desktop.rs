use std::ffi::c_void;

use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{IServiceProvider, IServiceProvider_Vtbl},
    },
    core::{BOOL, GUID, HRESULT, IUnknown_Vtbl, Interface},
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

use crate::{error::Result, windows_api::WindowsApi};

use crate::platform::info::is_windows_10;

pub const CLSID_IMMERSIVE_SHELL: GUID = GUID::from_u128(0xC2F03A33_21F5_47FA_B4BB_156362A2F239);
pub const IID_APPLICATION_VIEW_COLLECTION: GUID =
    GUID::from_u128(0x1841C6D7_4F9D_42C0_AF41_8747538F10E5);
pub const IID_APPLICATION_VIEW_COLLECTION_ALT: GUID =
    GUID::from_u128(0x2C08ADF0_A386_4B35_9250_0FE183476FCC);
pub const SID_VIRTUAL_DESKTOP_PINNED_APPS: GUID =
    GUID::from_u128(0xB5A399E7_1C87_46B8_88E9_FC5747B171BD);
pub const IID_VIRTUAL_DESKTOP_PINNED_APPS: GUID =
    GUID::from_u128(0x4CE81583_1E4C_4632_A621_07A53543148F);

pub struct RegistryVirtualDesktopManager {}

#[allow(dead_code)]
impl RegistryVirtualDesktopManager {
    fn get_virtual_desktops_folder() -> Result<RegKey> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        Ok(if is_windows_10() {
            let session_id = WindowsApi::current_session_id();
            hkcu.open_subkey(format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{session_id}\VirtualDesktops"))?
        } else {
            hkcu.open_subkey(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops")?
        })
    }

    fn read_desktop_name(desktops_folder: &RegKey, guid: &GUID) -> Option<String> {
        let key_path = format!(r"Desktops\{}", format_guid_braced(guid));
        let subkey = desktops_folder.open_subkey(key_path).ok()?;
        let name: String = subkey.get_value("Name").ok()?;
        let trimmed = name.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    }

    pub fn enum_virtual_desktops() -> Result<Vec<RegistryVirtualDesktop>> {
        let desktops = Self::get_virtual_desktops_folder()?;
        let current = desktops.get_raw_value("VirtualDesktopIDs")?.bytes;
        let mut result = Vec::new();
        for desktop_id in current.chunks_exact(16).map(Vec::from) {
            let mut desktop = RegistryVirtualDesktop::from(desktop_id);
            desktop.name = Self::read_desktop_name(&desktops, &desktop.guid);
            result.push(desktop);
        }
        Ok(result)
    }

    pub fn current_virtual_desktops() -> Result<RegistryVirtualDesktop> {
        let desktops = Self::get_virtual_desktops_folder()?;
        let current = desktops.get_raw_value("CurrentVirtualDesktop")?;
        let mut desktop = RegistryVirtualDesktop::from(current.bytes);
        desktop.name = Self::read_desktop_name(&desktops, &desktop.guid);
        Ok(desktop)
    }
}

#[allow(dead_code)]
pub struct RegistryVirtualDesktop {
    id: [u8; 16],
    guid: GUID,
    name: Option<String>,
}

#[allow(dead_code)]
impl RegistryVirtualDesktop {
    pub fn id(&self) -> String {
        format_guid_braced(&self.guid)
    }

    pub fn guid(&self) -> GUID {
        self.guid
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
}

impl From<GUID> for RegistryVirtualDesktop {
    fn from(guid: GUID) -> Self {
        let mut id: Vec<u8> = Vec::new();
        id.append(&mut guid.data1.to_le_bytes().to_vec());
        id.append(&mut guid.data2.to_le_bytes().to_vec());
        id.append(&mut guid.data3.to_le_bytes().to_vec());
        id.append(&mut guid.data4.to_vec());

        Self {
            id: id.try_into().expect("Invalid id length"),
            guid,
            name: None,
        }
    }
}

impl From<Vec<u8>> for RegistryVirtualDesktop {
    fn from(id: Vec<u8>) -> Self {
        Self {
            id: id.clone().try_into().expect("Invalid id length"),
            guid: GUID {
                data1: u32::from_le_bytes(id[0..4].try_into().unwrap()),
                data2: u16::from_le_bytes(id[4..6].try_into().unwrap()),
                data3: u16::from_le_bytes(id[6..8].try_into().unwrap()),
                data4: id[8..].try_into().unwrap(),
            },
            name: None,
        }
    }
}

/// Owned raw COM interface pointer that releases on drop.
pub(crate) struct RawComPtr(*mut c_void);

impl RawComPtr {
    pub fn from_raw(ptr: *mut c_void) -> Option<Self> {
        (!ptr.is_null()).then_some(Self(ptr))
    }

    pub fn as_raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for RawComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let vtbl = &*(*(self.0 as *const *const IUnknown_Vtbl));
                (vtbl.Release)(self.0);
            }
        }
    }
}

#[repr(C)]
pub(crate) struct IApplicationViewCollectionVtbl {
    pub base: IUnknown_Vtbl,
    pub get_views: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    pub get_views_by_z_order: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    pub get_views_by_app_user_model_id:
        unsafe extern "system" fn(*mut c_void, *const u16, *mut *mut c_void) -> HRESULT,
    pub get_view_for_hwnd:
        unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> HRESULT,
}

#[repr(C)]
pub(crate) struct IVirtualDesktopPinnedAppsVtbl {
    pub base: IUnknown_Vtbl,
    pub is_app_id_pinned: unsafe extern "system" fn(*mut c_void, *const u16, *mut BOOL) -> HRESULT,
    pub pin_app_id: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT,
    pub unpin_app_id: unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT,
    pub is_view_pinned: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut BOOL) -> HRESULT,
    pub pin_view: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
    pub unpin_view: unsafe extern "system" fn(*mut c_void, *mut c_void) -> HRESULT,
}

pub(crate) fn query_raw_service(
    provider: &IServiceProvider,
    service_id: &GUID,
    interface_id: &GUID,
) -> Result<RawComPtr> {
    let mut ptr: *mut c_void = std::ptr::null_mut();
    let this = provider.as_raw();
    let hr = unsafe {
        let vtbl = &*(*(this as *const *const IServiceProvider_Vtbl));
        (vtbl.QueryService)(this, service_id, interface_id, &mut ptr)
    };
    hr.ok()?;
    RawComPtr::from_raw(ptr)
        .ok_or_else(|| format!("QueryService returned null for {interface_id:?}").into())
}

pub fn format_guid_braced(guid: &GUID) -> String {
    format!(
        "{{{0:08X}-{1:04X}-{2:04X}-{3:02X}{4:02X}-{5:02X}{6:02X}{7:02X}{8:02X}{9:02X}{10:02X}}}",
        guid.data1,
        guid.data2,
        guid.data3,
        guid.data4[0],
        guid.data4[1],
        guid.data4[2],
        guid.data4[3],
        guid.data4[4],
        guid.data4[5],
        guid.data4[6],
        guid.data4[7],
    )
}
