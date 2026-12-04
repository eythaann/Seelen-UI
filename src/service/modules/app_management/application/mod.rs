#[cfg(windows)]
mod windows;

use std::{
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use slu_ipc::{AppIpc, IPC};

use crate::{error::Result, exit, log_error};

use super::domain::AppManagementSystem;

#[cfg(windows)]
type Platform = windows::WindowsAppManagement;

/// Explorer launches the GUI asynchronously. On a cold start, Tauri setup (which opens
/// the IPC listener) can take several seconds even when the launch succeeded.
const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);

/// How long to wait for the app to restore its IPC pipe after a system resume.
/// Tauri's async runtime can take several seconds to fully re-initialize.
const RESUME_GRACE: Duration = Duration::from_secs(10);

/// Max consecutive failures before giving up and stopping the service.
/// In debug builds we stop immediately after the first failure.
const MAX_CRASHES: u32 = if cfg!(debug_assertions) { 0 } else { 5 };

pub struct AppManager {
    platform: Platform,
    /// Set to `true` while the system is suspended; cleared on resume.
    /// Written by the lifecycle listener, read by the app monitoring thread.
    system_suspended: AtomicBool,
}

impl AppManager {
    pub fn instance() -> &'static Self {
        static MANAGER: LazyLock<AppManager> = LazyLock::new(AppManager::create);
        &MANAGER
    }

    fn create() -> Self {
        Self {
            platform: Platform::create(),
            system_suspended: AtomicBool::new(false),
        }
    }

    /// Returns whether the shell accepted the launch request.
    pub fn request_app_launch(&self) -> bool {
        self.platform
            .launch_app()
            .inspect_err(|err| log::error!("Failed to request Seelen UI launch: {err:?}"))
            .is_ok()
    }

    pub fn kill_app_instances(&self) -> Result<()> {
        log::info!("Killing all Seelen UI processes in current session");
        self.platform.kill_app_instances()
    }

    pub fn on_system_suspend(&self) {
        log::info!("System suspending — pausing app health checks.");
        self.system_suspended.store(true, Ordering::SeqCst);
    }

    pub fn on_system_resume(&self) {
        log::info!("System resuming — will restore app health checks after grace window.");
        self.system_suspended.store(false, Ordering::SeqCst);
    }

    /// Starts monitoring the Seelen UI app for the current session and restarts it automatically
    /// when it crashes or fails to start.
    ///
    /// `app_just_launched` should be `true` when the caller already launched the app so that the
    /// monitor gives it a startup grace window before counting a failure.
    pub fn start_monitoring(&'static self, app_just_launched: bool) {
        std::thread::spawn(move || self.monitoring_loop(app_just_launched));
    }

    fn monitoring_loop(&self, app_just_launched: bool) {
        let mut crash_count = 0u32;
        // Absolute deadline until which IPC failures are ignored (startup / resume grace).
        let mut grace_until: Option<Instant> =
            app_just_launched.then(|| Instant::now() + STARTUP_TIMEOUT);
        let mut was_suspended = false;

        loop {
            std::thread::sleep(Duration::from_secs(1));

            if crate::EXITING.load(Ordering::SeqCst) {
                return;
            }

            // ── Suspend / resume handling ─────────────────────────────────────────────

            if self.system_suspended.load(Ordering::SeqCst) {
                was_suspended = true;
                continue;
            }

            if was_suspended {
                // First iteration after waking up: reset failure state and grant a generous
                // grace window so the app has time to restore its IPC pipe.
                was_suspended = false;
                crash_count = 0;
                grace_until = Some(Instant::now() + RESUME_GRACE);
                log::info!(
                    "Resumed from sleep — crash counter reset, granting {}s grace window.",
                    RESUME_GRACE.as_secs()
                );
                continue;
            }

            // ── Normal health check ───────────────────────────────────────────────────

            let connected = AppIpc::can_stablish_connection();
            let was_waiting = grace_until.is_some();
            match ConnectionStatus::observe(connected, &mut grace_until, Instant::now()) {
                ConnectionStatus::Connected => {
                    if was_waiting || crash_count > 0 {
                        log::info!("Seelen UI IPC connected.");
                    }
                    crash_count = 0;
                    continue;
                }
                ConnectionStatus::Waiting => continue,
                ConnectionStatus::Missing => {}
            }

            // Failure: either the app was connected and just disappeared (runtime crash),
            // or a grace window expired without the app establishing IPC.
            crash_count += 1;
            log::warn!("Seelen UI is not running (failure #{crash_count}/{MAX_CRASHES}).");

            if crash_count > MAX_CRASHES {
                log::error!("Seelen UI failed {crash_count} times in a row, stopping service.");
                break;
            }

            log_error!(self.kill_app_instances());

            // Linear back-off: 500 ms, 1000 ms, 1500 ms, …
            let backoff = Duration::from_millis(500 * crash_count as u64);
            log::info!("Restarting Seelen UI in {}ms…", backoff.as_millis());
            std::thread::sleep(backoff);
            grace_until = self
                .request_app_launch()
                .then(|| Instant::now() + STARTUP_TIMEOUT);
        }

        log::error!("Seelen UI monitoring stopped after repeated failures.");
        exit(1);
    }
}

#[derive(Debug, PartialEq, Eq)]
enum ConnectionStatus {
    Connected,
    Waiting,
    Missing,
}

impl ConnectionStatus {
    fn observe(connected: bool, grace_until: &mut Option<Instant>, now: Instant) -> Self {
        if connected {
            *grace_until = None;
            Self::Connected
        } else if grace_until.is_some_and(|deadline| now < deadline) {
            Self::Waiting
        } else {
            Self::Missing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_cold_start_connects_and_subsequent_disconnect_is_immediate() {
        let start = Instant::now();
        let ready = start + Duration::from_secs(10);
        let mut deadline = Some(start + STARTUP_TIMEOUT);
        assert_eq!(
            ConnectionStatus::observe(false, &mut deadline, ready),
            ConnectionStatus::Waiting
        );
        assert_eq!(
            ConnectionStatus::observe(true, &mut deadline, ready),
            ConnectionStatus::Connected
        );
        assert_eq!(
            ConnectionStatus::observe(false, &mut deadline, ready + Duration::from_secs(1)),
            ConnectionStatus::Missing
        );
    }

    #[test]
    fn missing_ipc_is_reported_at_deadline_or_without_a_launch_request() {
        let now = Instant::now();
        let mut deadline = Some(now);
        assert_eq!(
            ConnectionStatus::observe(false, &mut deadline, now),
            ConnectionStatus::Missing
        );
        assert_eq!(
            ConnectionStatus::observe(false, &mut None, now),
            ConnectionStatus::Missing
        );
    }
}
