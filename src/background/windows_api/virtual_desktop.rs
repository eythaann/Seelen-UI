use std::{
    ffi::c_void,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
};

use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{
            Com::{IServiceProvider, IServiceProvider_Vtbl},
            Registry::{
                HKEY, HKEY_CURRENT_USER as WIN32_HKCU, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET,
                REG_NOTIFY_CHANGE_NAME, RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW,
            },
            Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects},
        },
    },
    core::{BOOL, GUID, HRESULT, HSTRING, IUnknown_Vtbl, Interface},
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

use crate::{error::Result, utils::spawn_named_thread, windows_api::WindowsApi};

const VIRTUAL_DESKTOPS_KEY: &str =
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops";
const WATCH_DEBOUNCE_MS: u32 = 150;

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
    fn session_virtual_desktops_path() -> String {
        let session_id = WindowsApi::current_session_id();
        format!(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{session_id}\VirtualDesktops"
        )
    }

    fn get_virtual_desktops_folder() -> Result<RegKey> {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        Ok(hkcu.open_subkey(VIRTUAL_DESKTOPS_KEY)?)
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
        let current_bytes = desktops
            .get_raw_value("CurrentVirtualDesktop")
            .ok()
            .filter(|v| v.bytes.len() == 16)
            .or_else(|| {
                let hkcu = RegKey::predef(HKEY_CURRENT_USER);
                hkcu.open_subkey(Self::session_virtual_desktops_path())
                    .ok()?
                    .get_raw_value("CurrentVirtualDesktop")
                    .ok()
                    .filter(|v| v.bytes.len() == 16)
            })
            .map(|v| v.bytes);

        if let Some(bytes) = current_bytes {
            let mut desktop = RegistryVirtualDesktop::from(bytes);
            desktop.name = Self::read_desktop_name(&desktops, &desktop.guid);
            return Ok(desktop);
        }

        Self::enum_virtual_desktops()?
            .into_iter()
            .next()
            .ok_or_else(|| "No native virtual desktops found".into())
    }

    /// Watches `Explorer\VirtualDesktops` (and `SessionInfo\{session_id}\VirtualDesktops` if
    /// present) via `RegNotifyChangeKeyValue` with a ~150ms debounce.
    pub fn watch_changes<F>(on_change: F) -> Result<RegistryVirtualDesktopWatcher>
    where
        F: Fn() + Send + Sync + 'static,
    {
        let mut targets = Vec::new();
        let main_key = open_notify_key(VIRTUAL_DESKTOPS_KEY)?;
        let main_event = create_event(false)?;
        register_key_notify(main_key.0, main_event.0)?;
        targets.push((main_key, main_event));

        let session_path = Self::session_virtual_desktops_path();
        if let Ok(session_key) = open_notify_key(&session_path) {
            let session_event = create_event(false)?;
            if register_key_notify(session_key.0, session_event.0).is_ok() {
                targets.push((session_key, session_event));
            }
        }

        let stop_event = Arc::new(create_event(true)?);
        let stop_flag = Arc::new(AtomicBool::new(false));

        let thread_stop_event = stop_event.clone();
        let thread_stop_flag = stop_flag.clone();
        let handle = spawn_named_thread("NativeVirtualDesktopWatcher", move || {
            let mut wait_handles = Vec::with_capacity(1 + targets.len());
            wait_handles.push(thread_stop_event.0);
            for (_, event) in &targets {
                wait_handles.push(event.0);
            }

            let rearm = |target_idx: usize, targets: &[(OwnedRegKey, OwnedEvent)]| -> bool {
                let (key, event) = &targets[target_idx];
                if let Err(err) = register_key_notify(key.0, event.0) {
                    log::warn!("Failed to re-arm virtual desktop registry watch: {err}");
                    return false;
                }
                true
            };

            loop {
                let status = unsafe { WaitForMultipleObjects(&wait_handles, false, INFINITE) };
                let idx = status.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                if thread_stop_flag.load(Ordering::Acquire) || idx == 0 || idx > targets.len() {
                    break;
                }

                if !rearm(idx - 1, &targets) {
                    break;
                }

                let mut failed = false;
                loop {
                    let debounce_status =
                        unsafe { WaitForMultipleObjects(&wait_handles, false, WATCH_DEBOUNCE_MS) };
                    if debounce_status == WAIT_TIMEOUT {
                        break;
                    }
                    let d_idx = debounce_status.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
                    if thread_stop_flag.load(Ordering::Acquire)
                        || d_idx == 0
                        || d_idx > targets.len()
                    {
                        return;
                    }
                    if !rearm(d_idx - 1, &targets) {
                        failed = true;
                        break;
                    }
                }

                if failed {
                    break;
                }

                if thread_stop_flag.load(Ordering::Acquire) {
                    break;
                }

                on_change();
            }
        });

        Ok(RegistryVirtualDesktopWatcher {
            stop_flag,
            stop_event,
            handle: Some(handle),
        })
    }
}

pub struct RegistryVirtualDesktopWatcher {
    stop_flag: Arc<AtomicBool>,
    stop_event: Arc<OwnedEvent>,
    handle: Option<JoinHandle<()>>,
}

impl Drop for RegistryVirtualDesktopWatcher {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        unsafe {
            let _ = SetEvent(self.stop_event.0);
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct OwnedRegKey(HKEY);

// Win32 HKEY handles can be passed to and closed on a worker thread.
unsafe impl Send for OwnedRegKey {}

impl Drop for OwnedRegKey {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

struct OwnedEvent(HANDLE);

// Win32 event HANDLEs are thread-safe kernel objects.
unsafe impl Send for OwnedEvent {}
unsafe impl Sync for OwnedEvent {}

impl Drop for OwnedEvent {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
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

fn open_notify_key(path: &str) -> Result<OwnedRegKey> {
    let mut key = HKEY::default();
    let subkey = HSTRING::from(path);
    let status = unsafe { RegOpenKeyExW(WIN32_HKCU, &subkey, Some(0), KEY_NOTIFY, &mut key) };
    status.ok()?;
    Ok(OwnedRegKey(key))
}

fn create_event(manual_reset: bool) -> Result<OwnedEvent> {
    let handle = unsafe { CreateEventW(None, manual_reset, false, None)? };
    Ok(OwnedEvent(handle))
}

fn register_key_notify(key: HKEY, event: HANDLE) -> Result<()> {
    let status = unsafe {
        RegNotifyChangeKeyValue(
            key,
            true,
            REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
            Some(event),
            true,
        )
    };
    status.ok()?;
    Ok(())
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
