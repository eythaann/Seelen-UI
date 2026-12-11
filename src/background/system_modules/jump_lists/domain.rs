use std::path::{Path, PathBuf};

use seelen_core::system_state::{AppJumpList, JumpListEntry, Relaunch};

use crate::error::Result;

pub trait JumpListsSystem: Sized + Send + Sync {
    /// Never fails: no OS calls here, resources are acquired in `init`.
    fn create() -> Self;

    /// Starts watching the Jump List files, reporting changes through `on_event`.
    fn init<F>(&mut self, on_event: F) -> Result<()>
    where
        F: Fn(JumpListsEvent) + Send + Sync + 'static;

    fn get_jump_list(&self, app: &JumpListApp) -> Result<AppJumpList>;

    fn launch_entry(&self, entry: &JumpListEntry, app: &JumpListApp) -> Result<()>;

    fn remove_entry(&self, entry: &JumpListEntry) -> Result<()>;

    /// Pins a destination (automatic or of a custom category) at the end of the pinned list, or
    /// unpins it. Tasks can't be pinned.
    fn set_entry_pinned(&self, entry: &JumpListEntry, pinned: bool) -> Result<()>;
}

#[derive(Debug, Clone)]
pub enum JumpListsEvent {
    /// Any Jump List changed on disk.
    Changed,
}

/// App owning a Jump List, as the dock knows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct JumpListApp {
    pub path: Option<PathBuf>,
    pub umid: Option<String>,
    pub relaunch: Option<Relaunch>,
}

impl JumpListApp {
    /// The program the dock launches for this app.
    pub fn program(&self) -> Option<&Path> {
        self.relaunch
            .as_ref()
            .map(|r| Path::new(&r.command))
            .or(self.path.as_deref())
    }

    pub fn args(&self) -> Option<String> {
        Some(self.relaunch.as_ref()?.args.as_ref()?.to_string())
    }
}
