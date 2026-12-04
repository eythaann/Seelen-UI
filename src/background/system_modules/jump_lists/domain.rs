use std::path::Path;

use seelen_core::system_state::{AppJumpList, JumpListEntry};

use crate::error::Result;

pub trait JumpListsSystem: Sized + Send + Sync {
    /// Never fails: no OS calls here.
    fn create() -> Self;

    fn get_jump_list(&self, path: Option<&Path>, umid: Option<&str>) -> Result<AppJumpList>;

    fn launch_entry(
        &self,
        entry: &JumpListEntry,
        app_path: Option<&Path>,
        app_args: Option<&str>,
        app_umid: Option<&str>,
    ) -> Result<()>;

    fn remove_entry(&self, entry: &JumpListEntry) -> Result<bool>;
}
