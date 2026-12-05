use std::{
    fs, io,
    path::{Path, PathBuf},
};

use windows::{
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::{GetProcAddress, LoadLibraryW},
        UI::WindowsAndMessaging::{GetPropW, HHOOK, SetWindowsHookExW, WH_CALLWNDPROC},
    },
    core::{PCWSTR, w},
};
use windows_core::Owned;

use crate::{
    error::{Result, ResultLogExt},
    system_modules::system_tray::application::windows::util::Util,
    utils::{atomic_write_file, constants::SEELEN_COMMON},
    windows_api::WindowsApi,
};

// ============================================================================
// DLL Function Types
// ============================================================================

/// Type for the GetMsgProc hook procedure exported by the DLL
type GetMsgProcFn = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;

// ============================================================================
// Hook Loader Implementation
// ============================================================================

// SAFETY: HHOOK is a Windows handle that is safe to share between threads
// even though it contains a raw pointer internally
unsafe impl Send for TrayHookLoader {}
unsafe impl Sync for TrayHookLoader {}

pub struct TrayHookLoader {
    // Drop order matches declaration order: hook is uninstalled before DLL is freed
    _hook_handle: Option<Owned<HHOOK>>,
    _dll_handle: Option<Owned<HMODULE>>,
}

impl TrayHookLoader {
    /// Creates a new loader, loads the DLL and installs the hook
    /// Events will be sent automatically through AppIpc
    pub fn new() -> Result<Self> {
        let dll_path = Self::get_dll_path()?;
        let dll_handle = Self::load_dll(&dll_path)?;
        let call_msg_proc = Self::get_proc_address::<GetMsgProcFn>(*dll_handle, "CallWndProc")?;

        let shell_tray = WindowsApi::find_window(None, None, None, Some("Shell_TrayWnd"))?;
        let (_pid, thread_id) = WindowsApi::window_thread_process_id(shell_tray);
        Self::log_taskband_info(shell_tray, thread_id);

        let hook_handle = unsafe {
            SetWindowsHookExW(
                WH_CALLWNDPROC,
                Some(call_msg_proc),
                Some((*dll_handle).into()),
                thread_id, // 0 = global hook for all threads
            )
            .map_err(|e| format!("Failed to install hook: {:?}", e))?
        };

        log::info!("Tray hook DLL loaded and installed successfully");

        Util::refresh_tray_icons().log_error();
        Util::refresh_taskbar_buttons().log_error();

        Ok(Self {
            _hook_handle: Some(unsafe { Owned::new(hook_handle) }),
            _dll_handle: Some(dll_handle),
        })
    }

    /// Diagnostic: the hook is only installed on the `Shell_TrayWnd` thread, so `ITaskbarList3`
    /// messages sent to the taskband are only captured if both windows share the same thread.
    fn log_taskband_info(shell_tray: HWND, tray_thread_id: u32) {
        let taskband = HWND(unsafe { GetPropW(shell_tray, w!("TaskbandHWND")) }.0);
        if taskband.is_invalid() {
            log::warn!("TaskbandHWND prop not found on Shell_TrayWnd");
            return;
        }
        let (_pid, taskband_thread_id) = WindowsApi::window_thread_process_id(taskband);
        log::info!(
            "TaskbandHWND: {:?}, class: {:?}, same thread as Shell_TrayWnd: {}",
            taskband,
            WindowsApi::get_class(taskband),
            taskband_thread_id == tray_thread_id
        );
    }

    /// Gets the DLL path, copying it to SEELEN_COMMON temp directory to avoid
    /// permission issues with MSIX installations (WindowsApps folder is restricted)
    fn get_dll_path() -> Result<PathBuf> {
        let exe_path = std::env::current_exe()?;
        let exe_dir = exe_path
            .parent()
            .ok_or("Failed to get executable directory")?;

        // Read the packaged bytes so an MSIX on another volume can use the same cache.
        let content = fs::read(exe_dir.join("sluhk.dll"))?;
        cache_tray_dll(SEELEN_COMMON.app_temp_dir(), &content)
    }

    /// Loads the DLL into memory
    fn load_dll(path: &Path) -> Result<Owned<HMODULE>> {
        let path_wide: Vec<u16> = path
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        unsafe {
            let handle = LoadLibraryW(PCWSTR(path_wide.as_ptr()))?;
            Ok(Owned::new(handle))
        }
    }

    /// Gets the address of an exported function
    fn get_proc_address<F>(dll_handle: HMODULE, name: &str) -> Result<F> {
        let name_cstr = std::ffi::CString::new(name)
            .map_err(|e| format!("Invalid function name '{}': {}", name, e))?;

        unsafe {
            let proc_addr =
                GetProcAddress(dll_handle, windows::core::PCSTR(name_cstr.as_ptr() as _));

            match proc_addr {
                Some(addr) => Ok(std::mem::transmute_copy(&addr)),
                None => Err(format!("Failed to get proc address for: {}", name).into()),
            }
        }
    }
}

impl Drop for TrayHookLoader {
    fn drop(&mut self) {
        // Owned<HHOOK> calls UnhookWindowsHookEx, Owned<HMODULE> calls FreeLibrary automatically.
        // Fields drop in declaration order: hook_handle first, then _dll_handle.
        log::info!("Tray hook unloaded");
    }
}

fn cache_tray_dll(dir: &Path, content: &[u8]) -> Result<PathBuf> {
    // Explorer can keep a DLL mapped after Seelen exits. Give each version its
    // own path and reuse an intact copy without opening it for writing.
    let hash = slu_utils::checksums::calculate_sha256(content);
    let path = dir.join(format!("sluhk-{hash}.dll"));
    match fs::read(&path) {
        Ok(bytes) if bytes == content => {
            remove_stale_tray_dlls(dir, &path);
            return Ok(path);
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }

    // Publish only a complete file. Another startup may already have published
    // and loaded the same version while this one was writing.
    if let Err(e) = atomic_write_file(&path, content)
        && !fs::read(&path).is_ok_and(|bytes| bytes == content)
    {
        return Err(e);
    }
    remove_stale_tray_dlls(dir, &path);
    Ok(path)
}

/// Best effort: copies still mapped by explorer can't be deleted, they are retried on the next start.
fn remove_stale_tray_dlls(dir: &Path, current: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path != current && name.starts_with("sluhk") && name.ends_with(".dll") {
            let _ = fs::remove_file(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Storage::FileSystem::FILE_SHARE_READ;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("slu-tray-dll-test-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn lock_for_read(path: &Path) -> io::Result<fs::File> {
        fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ.0)
            .open(path)
    }

    #[test]
    fn restart_and_upgrade_while_old_tray_files_are_locked() -> Result<()> {
        let dir = TestDir::new();
        let legacy = dir.0.join("sluhk.dll");
        fs::write(&legacy, b"old")?;
        let _legacy_lock = lock_for_read(&legacy)?;
        let first = cache_tray_dll(&dir.0, b"first")?;
        let _first_lock = lock_for_read(&first)?;
        assert_eq!(cache_tray_dll(&dir.0, b"first")?, first);
        let next = cache_tray_dll(&dir.0, b"next")?;
        assert_ne!(first, next);
        assert_eq!(fs::read(&first)?, b"first");
        assert_eq!(fs::read(&next)?, b"next");
        assert_eq!(fs::read(&legacy)?, b"old");
        Ok(())
    }

    #[test]
    fn repairs_a_damaged_cached_copy_from_packaged_bytes() -> Result<()> {
        let dir = TestDir::new();
        let path = cache_tray_dll(&dir.0, b"packaged")?;
        fs::write(&path, b"incomplete")?;
        assert_eq!(cache_tray_dll(&dir.0, b"packaged")?, path);
        assert_eq!(fs::read(&path)?, b"packaged");
        Ok(())
    }

    #[test]
    fn removes_unlocked_stale_copies() -> Result<()> {
        let dir = TestDir::new();
        let legacy = dir.0.join("sluhk.dll");
        fs::write(&legacy, b"old")?;
        let first = cache_tray_dll(&dir.0, b"first")?;
        let next = cache_tray_dll(&dir.0, b"next")?;
        assert!(!legacy.exists());
        assert!(!first.exists());
        assert_eq!(fs::read(&next)?, b"next");
        Ok(())
    }
}
