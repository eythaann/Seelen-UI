use slu_utils::windows::WindowsString;
use std::path::PathBuf;

use windows::{
    ApplicationModel::AppInfo,
    Win32::{
        Foundation::HANDLE,
        Storage::Packaging::Appx::GetApplicationUserModelId,
        System::Threading::{
            IsProcessCritical, PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_TERMINATE, TerminateProcess,
        },
        UI::WindowsAndMessaging::GetShellWindow,
    },
};
use windows_core::{BOOL, Owned};

use crate::{
    error::Result,
    windows_api::{WindowsApi, types::AppUserModelId},
};

use super::Process;

pub struct NativeProcess(u32);

impl NativeProcess {
    pub fn from_id(id: u32) -> Self {
        Self(id)
    }

    pub fn id(&self) -> u32 {
        self.0
    }

    pub fn exe_path(&self) -> Result<PathBuf> {
        let path_string = WindowsApi::exe_path_by_process(self.0)?;
        if path_string.is_empty() {
            return Err("exe path is empty".into());
        }
        Ok(PathBuf::from(path_string))
    }

    pub fn display_name(&self) -> Result<String> {
        let path = self.exe_path()?;
        match WindowsApi::get_executable_display_name(&path) {
            Ok(name) => Ok(name.trim_end_matches(".exe").to_owned()),
            Err(_) => Ok(path
                .file_stem()
                .ok_or("there is no file stem")?
                .to_string_lossy()
                .to_string()),
        }
    }

    pub fn is_frozen(&self) -> Result<bool> {
        WindowsApi::is_process_frozen(self.0)
    }

    pub fn created_at(&self) -> Result<u64> {
        let handle = WindowsApi::open_process(PROCESS_QUERY_LIMITED_INFORMATION, false, self.0)?;
        WindowsApi::process_creation_time(*handle)
    }

    pub fn parent_id(&self) -> Result<u32> {
        WindowsApi::parent_process_id(self.0)
    }

    pub fn kill(&self, expected_created_at: u64) -> Result<()> {
        if expected_created_at == 0 {
            return Err("cannot verify the target process".into());
        }

        // Check and terminate through the same handle so PID reuse cannot retarget the request.
        let handle = WindowsApi::open_process(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
            false,
            self.0,
        )?;
        if WindowsApi::process_creation_time(*handle)? != expected_created_at {
            return Err("the process ID has been reused".into());
        }

        let shell = unsafe { GetShellWindow() };
        if !shell.is_invalid() && WindowsApi::window_thread_process_id(shell).0 == self.0 {
            return Err("cannot terminate the desktop shell".into());
        }
        let mut critical = BOOL::default();
        unsafe { IsProcessCritical(*handle, &mut critical)? };
        if critical.as_bool() {
            return Err("cannot terminate a critical process".into());
        }

        unsafe { TerminateProcess(*handle, 1)? };
        Ok(())
    }
}

/// Windows only concepts of a process, use it only from Windows specific code.
pub trait WindowsProcessExt {
    fn open_handle(&self) -> Result<Owned<HANDLE>>;
    /// will fail if the process is owned by another user
    fn open_limited_handle(&self) -> Result<Owned<HANDLE>>;
    /// package app user model id, (appx, eg: "Microsoft.WindowsTerminal_8wekyb3d8bbwe!TerminalApp")
    fn package_app_user_model_id(&self) -> Result<AppUserModelId>;
    #[allow(dead_code)]
    fn package_app_info(&self) -> Result<AppInfo>;
}

impl WindowsProcessExt for Process {
    fn open_handle(&self) -> Result<Owned<HANDLE>> {
        WindowsApi::open_process(PROCESS_QUERY_INFORMATION, false, self.id())
    }

    fn open_limited_handle(&self) -> Result<Owned<HANDLE>> {
        WindowsApi::open_process(PROCESS_QUERY_LIMITED_INFORMATION, false, self.id())
    }

    fn package_app_user_model_id(&self) -> Result<AppUserModelId> {
        let hprocess = self.open_limited_handle()?;
        let mut len = 1024_u32;
        let mut id = WindowsString::new_to_fill(len as usize);
        unsafe { GetApplicationUserModelId(*hprocess, &mut len, Some(id.as_pwstr())).ok()? };
        Ok(AppUserModelId::Appx(id.to_string()))
    }

    fn package_app_info(&self) -> Result<AppInfo> {
        let app_info = AppInfo::GetFromAppUserModelId(&self.package_app_user_model_id()?.into())?;
        Ok(app_info)
    }
}

#[cfg(test)]
mod tests {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
    };

    use windows::Win32::System::Threading::CREATE_NO_WINDOW;

    use super::Process;

    #[test]
    fn kill_checks_process_identity_before_terminating() {
        // Keep the child waiting for input. Dropping the pipe also lets it exit on test failure.
        let mut child = Command::new("cmd.exe")
            .args(["/D", "/Q"])
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let process = Process::from_id(child.id());
        let created_at = process.created_at().unwrap();

        assert!(process.kill(0).is_err());
        assert!(process.kill(created_at + 1).is_err());
        assert!(child.try_wait().unwrap().is_none());

        process.kill(created_at).unwrap();
        assert_eq!(child.wait().unwrap().code(), Some(1));
    }
}
