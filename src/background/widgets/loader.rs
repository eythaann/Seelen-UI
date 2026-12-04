use std::{
    collections::HashMap,
    sync::{Arc, Weak, atomic::AtomicU8},
    time::Duration,
};

use seelen_core::{
    state::{Widget, WidgetInstanceMode, WidgetStatus},
    system_state::WindowHandle,
};
use tauri::{Emitter, Listener};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use uuid::Uuid;

use crate::{
    app::get_app_handle,
    error::ResultLogExt,
    get_tokio_handle,
    resources::RESOURCES,
    state::FULL_STATE,
    system_modules::monitors::MonitorManager,
    utils::lock_free::SyncHashMap,
    widgets::{
        WidgetWebviewLabel,
        creation_queue::CREATIONS,
        dispatch_trigger,
        manager::{GAME_MODE_ACTIVE, WIDGET_MANAGER},
        notify_widget_statuses_change,
        webview::{self, WidgetWebview},
    },
};

pub enum PodSource {
    Static,
    Runtime,
}

const LIVENESS_PROVE_INTERVAL: Duration = Duration::from_secs(5);
const LIVENESS_PROVE_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
const MOUNT_GRACE: Duration = Duration::from_secs(60);
const LIVENESS_PROVE_MAX_RETRIES: u8 = 5;
// Grace period after session resume or soft_restart to let the webview finish reloading.
const LIVENESS_RELOAD_GRACE_PERIOD: Duration = Duration::from_secs(10);

// Widgets sit occluded/background almost all the time, so the OS never signals real
// memory pressure to their renderer and the JS heap balloons unchecked. Simulating it
// periodically forces WebView2 to actually release freed pages back to the OS.
const MEMORY_PRESSURE_INTERVAL: Duration = Duration::from_secs(30);

pub struct WidgetDeployment {
    pub definition: Arc<Widget>,
    pub pods: SyncHashMap<WidgetWebviewLabel, WidgetPod>,
}

impl WidgetDeployment {
    pub fn new(definition: Arc<Widget>) -> Self {
        log::trace!("Registering widget: {}", definition.id);
        Self {
            definition,
            pods: SyncHashMap::new(),
        }
    }

    /// Will revaluate all widget instances and remove or add them based on current user settings
    pub fn reconcile(&self) {
        match self.definition.instances {
            WidgetInstanceMode::Single => {
                if self.pods.is_empty() {
                    let label = WidgetWebviewLabel::new(&self.definition.id, None, None);
                    let instance = WidgetPod::create(label, None, PodSource::Static);
                    self.pods.upsert(instance.label.clone(), instance);
                }
            }
            WidgetInstanceMode::Multiple => {
                let nil_id = Uuid::nil();
                if !self.definition.lazy && self.pods.is_empty() {
                    let label = WidgetWebviewLabel::new(&self.definition.id, None, Some(&nil_id));
                    let instance = WidgetPod::create(label, None, PodSource::Static);
                    self.pods.upsert(instance.label.clone(), instance);
                }

                let replicas_ids = FULL_STATE
                    .load()
                    .get_widget_instances_ids(&self.definition.id);

                // Remove deleted static instances; runtime pods are never evicted by reconcile.
                self.pods.retain(|(label, pod)| {
                    if matches!(pod.source, PodSource::Runtime) {
                        return true;
                    }
                    let instance_id = label.instance_id.expect("Missing instance id");
                    instance_id == nil_id || replicas_ids.contains(&instance_id)
                });

                // Add new instances
                for replica_id in replicas_ids {
                    if !self
                        .pods
                        .any(|(label, _)| label.instance_id == Some(replica_id))
                    {
                        let label =
                            WidgetWebviewLabel::new(&self.definition.id, None, Some(&replica_id));
                        let instance = WidgetPod::create(label, None, PodSource::Static);
                        self.pods.upsert(instance.label.clone(), instance);
                    }
                }
            }
            WidgetInstanceMode::ReplicaByMonitor => {
                let configs = FULL_STATE.load();
                let connected_ids = MonitorManager::instance().get_cached_ids();

                // Remove disabled or disconnected instances
                self.pods.retain(|(label, _)| {
                    let monitor_id = label.monitor_id.as_ref().expect("Missing monitor id");
                    connected_ids.contains(monitor_id)
                        && configs.is_widget_enable_on_monitor(&self.definition.id, monitor_id)
                });

                // Add new/enabled instances
                for monitor_id in connected_ids {
                    if self
                        .pods
                        .any(|(label, _)| label.monitor_id.as_ref() == Some(&monitor_id))
                    {
                        continue;
                    }

                    if !configs.is_widget_enable_on_monitor(&self.definition.id, &monitor_id) {
                        continue;
                    }

                    let label =
                        WidgetWebviewLabel::new(&self.definition.id, Some(&monitor_id), None);
                    let instance = WidgetPod::create(label, None, PodSource::Static);
                    self.pods.upsert(instance.label.clone(), instance);
                }
            }
        }
    }

    pub fn start_all_webviews(&self) {
        self.pods.for_each(|(_k, pod)| {
            pod.run(&self.definition);
        });
    }

    pub fn start_webview(&self, label: &WidgetWebviewLabel) {
        self.pods.get(label, |pod| {
            pod.run(&self.definition);
        });
    }

    pub fn create_runtime_instance(&self, instance_id: &Uuid, owner_hwnd: Option<WindowHandle>) {
        let label = WidgetWebviewLabel::new(&self.definition.id, None, Some(instance_id));
        let instance = WidgetPod::create(label, owner_hwnd, PodSource::Runtime);
        self.pods.upsert(instance.label.clone(), instance);
    }

    pub fn kill_pod(&self, label: &WidgetWebviewLabel) {
        self.pods.remove(label);
    }
}

pub struct WidgetPod {
    pub label: WidgetWebviewLabel,
    pub source: PodSource,

    window: Option<WidgetWebview>,
    generation: Arc<()>,
    hwnd: Option<WindowHandle>,
    early_status: HashMap<WindowHandle, WidgetStatus>,
    _status: WidgetStatus,
    owner_hwnd: Option<WindowHandle>,

    live: Arc<tokio::sync::Notify>,
    liveness_prove_handle: Option<tokio::task::JoinHandle<()>>,
    memory_pressure_handle: Option<tokio::task::JoinHandle<()>>,
    retries: Arc<AtomicU8>,
}

impl WidgetPod {
    fn create(
        label: WidgetWebviewLabel,
        owner_hwnd: Option<WindowHandle>,
        source: PodSource,
    ) -> Self {
        Self {
            label,
            source,
            window: None,
            generation: Arc::new(()),
            hwnd: None,
            early_status: HashMap::new(),
            _status: WidgetStatus::Pending,
            owner_hwnd,
            live: Arc::new(tokio::sync::Notify::new()),
            liveness_prove_handle: None,
            memory_pressure_handle: None,
            retries: Arc::new(AtomicU8::new(0)),
        }
    }

    pub fn status(&self) -> &WidgetStatus {
        &self._status
    }

    pub fn hwnd(&self) -> Option<WindowHandle> {
        self.hwnd
    }

    pub fn report_status(&mut self, hwnd: WindowHandle, status: WidgetStatus) -> bool {
        if self.hwnd == Some(hwnd) {
            self.set_status(status);
            return self.is_ready();
        }
        if self.status() == &WidgetStatus::Creating {
            self.early_status.insert(hwnd, status);
        }
        false
    }

    fn initial_window_status(&mut self, hwnd: WindowHandle) -> WidgetStatus {
        std::mem::take(&mut self.early_status)
            .remove(&hwnd)
            .unwrap_or(WidgetStatus::Mounting)
    }

    fn matches_generation(&self, generation: &Weak<()>) -> bool {
        std::ptr::eq(Arc::as_ptr(&self.generation), generation.as_ptr())
    }

    pub fn set_status(&mut self, status: WidgetStatus) {
        log::trace!(target: &self.label.decoded, "status changed to: {status:?}");
        self._status = status;
        notify_widget_statuses_change();
    }

    pub fn is_ready(&self) -> bool {
        self.window.is_some() && self.status() == &WidgetStatus::Ready
    }

    fn within_initial_mount_grace(
        &self,
        now: tokio::time::Instant,
        deadline: tokio::time::Instant,
    ) -> bool {
        self.status() == &WidgetStatus::Mounting && now < deadline
    }

    pub fn prepare_reload(&mut self) -> Option<tauri::WebviewWindow> {
        let window = self.window.as_ref()?.handle();
        self.set_status(WidgetStatus::Restarting);
        Some(window)
    }

    fn run(&mut self, definition: &Arc<Widget>) {
        if self.status() != &WidgetStatus::Pending {
            return;
        }

        self.set_status(WidgetStatus::Creating);
        let label = self.label.clone();
        let definition = definition.clone();
        let owner = self.owner_hwnd;
        let popup = definition.lazy.then(|| definition.id.clone());
        CREATIONS.schedule(popup, &self.generation, move |generation| {
            let created = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                WidgetWebview::create(&definition, &label, owner)
            }))
            .unwrap_or_else(|_| Err("WebView2 window creation panicked".into()))
            .and_then(|window| {
                let hwnd = webview::native_window(&window.0)?.handle();
                Ok((window, hwnd))
            });
            let (window, hwnd) = match created {
                Ok(result) => result,
                Err(err) => {
                    log::error!("Failed to create webview {label}: {err}");
                    Self::with_current(&label, &generation, |pod| {
                        pod.set_status(WidgetStatus::CrashedOnCreation);
                    });
                    return;
                }
            };
            Self::watch_destruction(&window, label.clone(), generation.clone());
            if definition.debug {
                window.0.open_devtools();
            }
            // If reconcile removed this pod while WebView2 was busy, dispose
            // of the orphan outside the registry, before the next queued build.
            let mut created = Some(window);
            let ready = Self::with_current(&label, &generation, |pod| {
                pod.window = created.take();
                pod.hwnd = Some(hwnd);
                let status = pod.initial_window_status(hwnd);
                pod.set_status(status);
                pod.start_liveness_prove();
                pod.start_memory_pressure_simulation();
                pod.is_ready()
            });
            if ready == Some(true) {
                dispatch_trigger(&label, None).log_error();
            }
        });
    }

    fn with_current<T>(
        label: &WidgetWebviewLabel,
        generation: &Weak<()>,
        f: impl FnOnce(&mut Self) -> T,
    ) -> Option<T> {
        WIDGET_MANAGER
            .deployments
            .get(&label.widget_id, |deploy| {
                deploy
                    .pods
                    .get(label, |pod| {
                        pod.matches_generation(generation).then(|| f(pod))
                    })
                    .flatten()
            })
            .flatten()
    }

    fn watch_destruction(window: &WidgetWebview, label: WidgetWebviewLabel, generation: Weak<()>) {
        window.0.on_window_event(move |event| {
            if let tauri::WindowEvent::Destroyed = event {
                // Reconcile after leaving the native destruction callback.
                let label = label.clone();
                let generation = generation.clone();
                std::thread::spawn(move || {
                    WIDGET_MANAGER.deployments.get(&label.widget_id, |deploy| {
                        if !deploy
                            .pods
                            .get(&label, |pod| pod.matches_generation(&generation))
                            .unwrap_or(false)
                        {
                            return;
                        }
                        deploy.kill_pod(&label);
                        deploy.reconcile();
                        // suspend_all() destroys every widget when game mode starts; respawning
                        // here would bring them back on top of the game. resume_all() starts
                        // them again once game mode ends.
                        if !deploy.definition.lazy
                            && !GAME_MODE_ACTIVE.load(std::sync::atomic::Ordering::Acquire)
                        {
                            deploy.start_all_webviews();
                        }
                    });
                });
            }
        });
    }

    fn start_memory_pressure_simulation(&mut self) {
        let Some(window) = &self.window else {
            return;
        };
        let webview = window.handle();

        let handle = get_tokio_handle().spawn(async move {
            loop {
                tokio::time::sleep(MEMORY_PRESSURE_INTERVAL).await;
                webview::simulate_memory_pressure(&webview);
            }
        });

        self.memory_pressure_handle = Some(handle);
    }

    fn start_liveness_prove(&mut self) {
        if let Some(window) = &self.window {
            let live = self.live.clone();
            window.0.listen("internal::liveness-pong", move |_event| {
                live.notify_waiters();
            });
        }

        let live = self.live.clone();
        let label = self.label.clone();
        let generation = Arc::downgrade(&self.generation);
        let retries = self.retries.clone();

        let handle = get_tokio_handle().spawn(async move {
            let app = get_app_handle();
            let mut was_suspended = false;
            let mount_deadline = tokio::time::Instant::now() + MOUNT_GRACE;
            let mut missed_once = false;

            loop {
                tokio::time::sleep(LIVENESS_PROVE_INTERVAL).await;
                if !crate::platform::session::is_interactive() {
                    was_suspended = true;
                    continue;
                }

                // After session resume, reset state and wait for webview to finish reloading.
                if was_suspended {
                    was_suspended = false;
                    missed_once = false;
                    retries.store(0, std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(LIVENESS_RELOAD_GRACE_PERIOD).await;
                    continue;
                }

                // notify_waiters remembers notifications from creation of this future.
                // Register before sending: the reply can arrive inside emit_to.
                let pong = live.notified();
                let _ = app.emit_to(&label.raw, "internal::liveness-ping", ());

                tokio::select! {
                    _ = pong => {
                        missed_once = false;
                        // Widget is healthy: reset consecutive failure counter.
                        retries.store(0, std::sync::atomic::Ordering::SeqCst);
                    }
                    _ = tokio::time::sleep(LIVENESS_PROVE_WAIT_TIMEOUT) => {
                        if Self::with_current(&label, &generation, |pod| {
                            pod.within_initial_mount_grace(tokio::time::Instant::now(), mount_deadline)
                        }) == Some(true) {
                            log::debug!("Liveness ping missed during initial mount of {label}");
                            continue;
                        }
                        if !missed_once {
                            missed_once = true;
                            continue;
                        }
                        missed_once = false;
                        let attempt = retries.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        log::warn!("Liveness prove failed for {label} (attempt {}/{LIVENESS_PROVE_MAX_RETRIES}), reloading webview.", attempt + 1);

                        if attempt < LIVENESS_PROVE_MAX_RETRIES {
                            let window = Self::with_current(&label, &generation, Self::prepare_reload).flatten();
                            if let Some(window) = window {
                                window.reload().log_error();
                            }
                        } else {
                            log::error!("Liveness prove failed for {label} too many times, giving up.");
                            let lang = rust_i18n::locale();
                            let widget_name = RESOURCES
                                .widgets
                                .read_async(&label.widget_id, |_, w| {
                                    w.metadata.display_name.get(&lang).to_string()
                                })
                                .await
                                .unwrap_or_else(|| label.widget_id.to_string());
                            app.dialog()
                                .message(t!("widget_liveness.failed_description", widget_name = widget_name))
                                .title(t!("widget_liveness.failed_title"))
                                .kind(MessageDialogKind::Error)
                                .buttons(MessageDialogButtons::Ok)
                                .show(|_| {});
                            break;
                        }
                    }
                }
            }
        });

        self.liveness_prove_handle = Some(handle);
    }
}

impl Drop for WidgetPod {
    fn drop(&mut self) {
        log::trace!(target: &self.label.decoded, "dropped");
        if let Some(handle) = self.liveness_prove_handle.take() {
            handle.abort();
        }
        if let Some(handle) = self.memory_pressure_handle.take() {
            handle.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_first_mount_can_defer_watchdog_recovery() {
        let label = WidgetWebviewLabel::new(&"@seelen/weg-preview".into(), None, None);
        let mut pod = WidgetPod::create(label, None, PodSource::Static);
        let now = tokio::time::Instant::now();
        let deadline = now + MOUNT_GRACE;
        pod._status = WidgetStatus::Mounting;
        assert!(pod.within_initial_mount_grace(now, deadline));
        assert!(!pod.within_initial_mount_grace(deadline, deadline));
        for status in [WidgetStatus::Ready, WidgetStatus::Restarting] {
            pod._status = status;
            assert!(!pod.within_initial_mount_grace(now, deadline));
        }
    }

    #[test]
    fn readiness_reported_during_creation_belongs_to_the_reporting_window() {
        let label = WidgetWebviewLabel::new(&"@seelen/weg-preview".into(), None, None);
        let mut pod = WidgetPod::create(label.clone(), None, PodSource::Static);
        pod._status = WidgetStatus::Creating;
        assert!(!pod.report_status(101, WidgetStatus::Ready));
        assert!(!pod.report_status(99, WidgetStatus::Restarting));
        assert_eq!(pod.initial_window_status(101), WidgetStatus::Ready);
        assert!(!pod.report_status(101, WidgetStatus::Ready));
        assert_eq!(pod.initial_window_status(102), WidgetStatus::Mounting);

        let old = Arc::downgrade(&pod.generation);
        drop(pod);
        let replacement = WidgetPod::create(label, None, PodSource::Static);
        assert!(!replacement.matches_generation(&old));
    }
}
