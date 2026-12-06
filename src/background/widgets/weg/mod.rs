pub mod cli;
pub mod handler;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
use self::windows as imp;
#[cfg(windows)]
pub use self::windows::listen_for_taskbar_changes;

use seelen_core::state::WegItemData;
use slu_ipc::messages::SvcAction;

use crate::{
    cli::ServicePipe,
    error::{Result, ResultLogExt},
    platform::monitor::Monitor,
    state::FULL_STATE,
};

pub struct SeelenWeg {}

impl SeelenWeg {
    #[allow(dead_code)]
    pub fn get_weg_size_on_monitor(monitor: &Monitor) -> Result<i32> {
        let state = FULL_STATE.load();
        let settings: &seelen_core::state::SeelenWegSettings = &state.settings.by_widget.weg;
        let total_size = (settings.total_size() as f64 * monitor.scale_factor()?) as i32;
        Ok(total_size)
    }

    // ====================
    // TASKBAR HIDDEN LOGIC
    // ====================
    //
    // The actual hide/restore of the native taskbar is performed by the service
    // (see src/service/shutdown.rs), which owns the "was it hidden" flag so it can
    // safely restore on shutdown even if the main app crashes. This app only
    // requests the action via IPC.

    pub fn hide_native_taskbar() {
        #[cfg(windows)]
        imp::attach_taskbar_guard();
        let _ = ServicePipe::request(SvcAction::HideNativeTaskbar);
    }

    pub fn restore_native_taskbar() -> Result<()> {
        // Best effort: the service detaches the guard again before restoring the taskbar.
        #[cfg(windows)]
        imp::detach_taskbar_guard().log_error();
        ServicePipe::request(SvcAction::RestoreNativeTaskbar)
    }

    /// Apps pinned to the native taskbar of the OS, used to import them on the first run.
    pub fn native_pinned_apps() -> Result<Vec<WegItemData>> {
        imp::native_pinned_apps()
    }
}
