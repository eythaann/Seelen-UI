#[cfg(windows)]
mod windows;

use std::{path::Path, sync::LazyLock};

use seelen_core::system_state::{AppJumpList, JumpListEntry};

use crate::error::Result;

use super::domain::JumpListsSystem;

#[cfg(windows)]
type Platform = windows::WindowsJumpLists;

pub struct JumpListsManager {
    platform: Platform,
}

impl JumpListsManager {
    pub fn instance() -> &'static Self {
        static MANAGER: LazyLock<JumpListsManager> = LazyLock::new(JumpListsManager::create);
        &MANAGER
    }

    fn create() -> Self {
        Self {
            platform: Platform::create(),
        }
    }

    pub fn get_jump_list(&self, path: Option<&Path>, umid: Option<&str>) -> Result<AppJumpList> {
        self.platform.get_jump_list(path, umid)
    }

    pub fn launch_entry(
        &self,
        entry: &JumpListEntry,
        app_path: Option<&Path>,
        app_args: Option<&str>,
        app_umid: Option<&str>,
    ) -> Result<()> {
        self.platform
            .launch_entry(entry, app_path, app_args, app_umid)
    }

    pub fn remove_entry(&self, entry: &JumpListEntry) -> Result<bool> {
        self.platform.remove_entry(entry)
    }
}
