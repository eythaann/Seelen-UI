mod ddcci;
mod wmi_types;

use std::{sync::Arc, time::Duration};

use crossbeam_channel::RecvTimeoutError;
use seelen_core::system_state::MonitorId;
use wmi::WMIConnection;

use crate::{
    error::Result,
    platform::monitor::{Monitor, WindowsMonitorExt},
    system_modules::brightness::domain::{BrightnessEvent, BrightnessSystem},
    utils::lock_free::{SyncVec, TracedMutex},
};

use self::{
    ddcci::{DdcciBrightnessValues, PhysicalMonitorHandle},
    wmi_types::{
        WmiMonitorBrightness, WmiMonitorBrightnessEvent, WmiMonitorBrightnessMethods,
        WmiSetBrightnessPayload,
    },
};

/// `WBEM_E_NOT_SUPPORTED`: the provider has no instances to offer on this hardware.
const WBEM_E_NOT_SUPPORTED: i32 = 0x8004100C_u32 as i32;

/// Time given to the monitors to apply a display change before reading them. Meanwhile they can
/// fail the DDC/CI requests, or answer with the brightness of the previous mode (HDR and SDR
/// usually have a different one).
const DDCCI_SETTLE_DELAY: Duration = Duration::from_secs(5);

/// Waits before reading again the panels that failed with a transient DDC/CI error. The number
/// of retries is bounded on purpose, see `Panels::worker`.
const DDCCI_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(10),
    Duration::from_secs(20),
];

/// Serializes every DDC/CI transaction (reads and writes) *together with* the publication
/// of its result into `Panels::ddcci`. Holding the lock across both steps means a
/// read that started before a write can never overwrite the written value afterwards.
/// Concurrent transactions over the same I2C bus can also corrupt each other.
static DDCCI_LOCK: TracedMutex<()> = TracedMutex::new(());

type EventCallback = Box<dyn Fn(BrightnessEvent) + Send + Sync>;

/// Tracks the brightness of every panel, keyed by the stable id of the monitor showing it.
/// A monitor usually has a single panel, but a cloned/mirrored group has one per display.
pub struct WindowsBrightness {
    panels: Option<Arc<Panels>>,
    /// Requests to the background worker (owned by it while the panels exist).
    worker_tx: Option<crossbeam_channel::Sender<WorkerMessage>>,
}

impl BrightnessSystem for WindowsBrightness {
    fn create() -> Self {
        Self {
            panels: None,
            worker_tx: None,
        }
    }

    fn init<F>(&mut self, on_event: F) -> Result<()>
    where
        F: Fn(BrightnessEvent) + Send + Sync + 'static,
    {
        let panels = Arc::new(Panels {
            wmi: SyncVec::new(),
            ddcci: SyncVec::new(),
            on_event: Box::new(on_event),
        });
        self.panels = Some(panels.clone());

        let (worker_tx, worker_rx) = crossbeam_channel::unbounded();
        let worker_panels = panels.clone();
        std::thread::spawn(move || worker_panels.worker(worker_rx));
        self.worker_tx = Some(worker_tx.clone());

        panels.listen_wmi(worker_tx)
    }

    fn rescan(&self) {
        if let Some(tx) = &self.worker_tx {
            let _ = tx.send(WorkerMessage::Rescan);
        }
    }

    fn brightness(&self, id: &MonitorId) -> Option<u8> {
        let panels = self.panels.as_ref()?;
        panels
            .wmi
            .find_and_clone(|panel| &panel.monitor_id == id)
            .map(|panel| panel.percent)
            .or_else(|| {
                panels
                    .ddcci
                    .find_and_clone(|panel| &panel.monitor_id == id)
                    .map(|panel| panel.percent())
            })
    }

    fn set_brightness(&self, id: &MonitorId, percent: u8) -> Result<()> {
        let panels = self.panels.as_ref().ok_or("Brightness not initialized")?;

        let mut supported = false;
        for panel in panels.wmi.to_vec() {
            if &panel.monitor_id == id {
                supported = true;
                // the cached value is updated by the WMI notification
                wmi_set(&panel.instance_name, percent)?;
            }
        }
        supported |= panels.ddcci_set(id, percent)?;

        if !supported {
            return Err("Monitor does not support brightness control".into());
        }
        Ok(())
    }
}

impl Drop for WindowsBrightness {
    fn drop(&mut self) {
        if let Some(tx) = self.worker_tx.take() {
            let _ = tx.send(WorkerMessage::Stop);
        }
    }
}

enum WorkerMessage {
    /// A display was added/removed, re-enumerate monitors.
    Rescan,
    Stop,
}

/// Known panels, shared with the background worker and the WMI listener.
struct Panels {
    /// Internal displays (laptops), managed through WMI.
    wmi: SyncVec<WmiPanel>,
    /// External displays, managed through DDC/CI. Written only while holding `DDCCI_LOCK`.
    ddcci: SyncVec<DdcciPanel>,
    on_event: EventCallback,
}

impl Panels {
    fn emit_changed(&self) {
        (self.on_event)(BrightnessEvent::Changed);
    }

    /// WMI does notify brightness changes (keyboard keys, Windows settings, power plans).
    fn listen_wmi(
        self: &Arc<Self>,
        worker_tx: crossbeam_channel::Sender<WorkerMessage>,
    ) -> Result<()> {
        let wmi = WMIConnection::with_namespace_path("ROOT\\WMI")?;
        if wmi_query(&wmi)?.is_none() {
            log::debug!("Monitor brightness is not supported through WMI on this system");
            return Ok(());
        }

        let panels = self.clone();
        std::thread::spawn(move || {
            let wmi = WMIConnection::with_namespace_path("ROOT\\WMI")?;
            for event in wmi.notification::<WmiMonitorBrightnessEvent>()? {
                let Ok(event) = event else {
                    continue;
                };
                if !panels.on_wmi_event(event) {
                    let _ = worker_tx.send(WorkerMessage::Rescan);
                }
            }
            Result::Ok(())
        });
        Ok(())
    }

    /// Returns false if the event is about an unknown panel.
    fn on_wmi_event(&self, event: WmiMonitorBrightnessEvent) -> bool {
        let mut known = false;
        let mut changed = false;
        self.wmi.for_each(|panel| {
            if panel.instance_name == event.instance_name {
                known = true;
                changed |= panel.percent != event.brightness;
                panel.percent = event.brightness;
            }
        });
        if changed {
            self.emit_changed();
        }
        known
    }

    /// Background loop: pairs the panels with the monitors on demand.
    ///
    /// DDC/CI is intentionally never polled: some monitors reset their signal and go black for
    /// a few seconds under periodic DDC/CI traffic. Panels are only read on (re)scans and
    /// written on user request, so changes made from the monitor's own OSD are picked up on
    /// the next rescan.
    ///
    /// A display change is followed by a single DDC/CI scan once the monitors settle, and only
    /// the monitors that fail with a transient error are read again, a few times.
    fn worker(&self, rx: crossbeam_channel::Receiver<WorkerMessage>) {
        self.scan_wmi();
        let mut retries = DDCCI_RETRY_DELAYS.iter();
        let mut next = DdcciScan::retry(self.scan_ddcci(None), &mut retries);
        loop {
            let message = match &next {
                Some(scan) => rx.recv_timeout(scan.delay),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(WorkerMessage::Rescan) => {
                    // collapse bursts of display events into a single scan
                    let mut stop = false;
                    while let Ok(message) = rx.try_recv() {
                        stop |= matches!(message, WorkerMessage::Stop);
                    }
                    if stop {
                        return;
                    }
                    self.scan_wmi();
                    retries = DDCCI_RETRY_DELAYS.iter();
                    next = Some(DdcciScan {
                        delay: DDCCI_SETTLE_DELAY,
                        only: None,
                    });
                }
                Err(RecvTimeoutError::Timeout) => {
                    let only = next.take().and_then(|scan| scan.only);
                    next = DdcciScan::retry(self.scan_ddcci(only.as_deref()), &mut retries);
                }
                Ok(WorkerMessage::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Looks for the WMI panels behind the connected monitors.
    fn scan_wmi(&self) {
        if scan_targets().is_some_and(|targets| self.wmi_scan(&targets)) {
            self.emit_changed();
        }
    }

    /// Looks for the DDC/CI panels behind the connected monitors, or only behind the ones in
    /// `only`. Returns the monitors whose read failed with a transient error.
    fn scan_ddcci(&self, only: Option<&[MonitorId]>) -> Vec<MonitorId> {
        let Some(targets) = scan_targets() else {
            return Vec::new();
        };
        let (changed, failed) = self.ddcci_scan(&targets, only);
        if changed {
            self.emit_changed();
        }
        failed
    }

    /// Returns whether the known WMI panels changed.
    fn wmi_scan(&self, targets: &[ScanTarget]) -> bool {
        let found = match wmi_read(targets) {
            Ok(found) => found,
            Err(err) => {
                log::warn!("Failed to read WMI brightness: {err}");
                return false;
            }
        };
        let changed = self.wmi.to_vec() != found;
        self.wmi.replace(found);
        changed
    }

    /// Reads the panels of every target, or only of the monitors in `only` keeping the rest as
    /// they are. Returns whether the known DDC/CI panels changed, and the monitors with a panel
    /// that failed with a transient error.
    fn ddcci_scan(
        &self,
        targets: &[ScanTarget],
        only: Option<&[MonitorId]>,
    ) -> (bool, Vec<MonitorId>) {
        // Panels controlled through WMI (laptop internal panels) are never probed through
        // DDC/CI: it is useless for them, and on some machines the kernel crashes inside
        // `win32kfull!CPhysicalMonitorHandle::DdcciGetVCPFeature` (#2052).
        let wmi_ids: Vec<MonitorId> = self
            .wmi
            .to_vec()
            .into_iter()
            .map(|p| p.monitor_id)
            .collect();

        let _guard = DDCCI_LOCK.lock();
        let previous = self.ddcci.to_vec();
        let mut found: Vec<DdcciPanel> = match only {
            Some(only) => previous
                .iter()
                .filter(|panel| !only.contains(&panel.monitor_id))
                .cloned()
                .collect(),
            None => Vec::new(),
        };
        let mut failed = Vec::new();
        for target in targets {
            let ScanTarget { monitor, id, name } = target;
            if only.is_some_and(|only| !only.contains(id)) {
                continue;
            }
            if wmi_ids.contains(id) {
                log::debug!("Skipping DDC/CI on {name} ({id}): controlled through WMI");
                continue;
            }
            let Ok(panels) = ddcci::physical_monitors(monitor) else {
                continue;
            };
            for handle in panels {
                let description = handle.description();
                match ddcci_read(&handle) {
                    Ok(values) => {
                        log::debug!(
                            "DDC/CI brightness available on {name} / {description} ({id}): {values:?}"
                        );
                        found.push(DdcciPanel {
                            monitor_id: id.clone(),
                            handle: Arc::new(handle),
                            values,
                        });
                    }
                    Err(err) => {
                        log::debug!(
                            "DDC/CI brightness unavailable on {name} / {description} ({id}): {err:?}"
                        );
                        if err.is_transient() && !failed.contains(id) {
                            failed.push(id.clone());
                        }
                    }
                }
            }
        }
        // stable sort: the panels of a cloned group keep their order
        found.sort_by(|a, b| a.monitor_id.0.cmp(&b.monitor_id.0));

        let changed = previous.len() != found.len()
            || previous
                .iter()
                .zip(&found)
                .any(|(a, b)| a.monitor_id != b.monitor_id || a.values != b.values);
        self.ddcci.replace(found);
        (changed, failed)
    }

    /// Returns whether the monitor has any DDC/CI panel.
    fn ddcci_set(&self, id: &MonitorId, percent: u8) -> Result<bool> {
        let guard = DDCCI_LOCK.lock();
        // resolve under the lock: a rescan may have replaced the handles meanwhile
        let panels: Vec<DdcciPanel> = self
            .ddcci
            .to_vec()
            .into_iter()
            .filter(|panel| &panel.monitor_id == id)
            .collect();

        for target in &panels {
            let raw = target.raw_from_percent(percent);
            target.handle.ddcci_set_brightness(raw)?;
            self.ddcci.for_each(|panel| {
                if Arc::ptr_eq(&panel.handle, &target.handle) {
                    panel.values.current = raw;
                }
            });
        }
        drop(guard);

        if !panels.is_empty() {
            self.emit_changed();
        }
        Ok(!panels.is_empty())
    }
}

/// A connected monitor to look for panels on.
struct ScanTarget {
    monitor: Monitor,
    id: MonitorId,
    name: String,
}

/// A DDC/CI scan waiting for its time.
#[derive(Debug, PartialEq, Eq)]
struct DdcciScan {
    delay: Duration,
    /// Monitors to read, `None` for all of them.
    only: Option<Vec<MonitorId>>,
}

impl DdcciScan {
    /// Schedules a new read of the failed monitors, `None` if there is nothing left to do.
    fn retry(
        failed: Vec<MonitorId>,
        delays: &mut std::slice::Iter<'static, Duration>,
    ) -> Option<Self> {
        if failed.is_empty() {
            return None;
        }
        Some(Self {
            delay: *delays.next()?,
            only: Some(failed),
        })
    }
}

/// One panel reachable through WMI, which already works with percentages.
#[derive(Debug, Clone, PartialEq, Eq)]
struct WmiPanel {
    monitor_id: MonitorId,
    /// e.g. `DISPLAY\BOE0900\4&10fd3ab1&0&UID265988_0`
    instance_name: String,
    percent: u8,
}

/// One physical panel reachable through DDC/CI. Brightness is exposed as a percentage
/// regardless of the raw range reported by the panel.
#[derive(Debug, Clone)]
struct DdcciPanel {
    monitor_id: MonitorId,
    handle: Arc<PhysicalMonitorHandle>,
    values: DdcciBrightnessValues,
}

impl DdcciPanel {
    fn percent(&self) -> u8 {
        let DdcciBrightnessValues { min, current, max } = self.values;
        let span = max.saturating_sub(min).max(1);
        let current = current.clamp(min, max) - min;
        ((current as u64 * 100 + span as u64 / 2) / span as u64) as u8
    }

    fn raw_from_percent(&self, percent: u8) -> u32 {
        let DdcciBrightnessValues { min, max, .. } = self.values;
        let span = max.saturating_sub(min) as u64;
        min + ((percent.min(100) as u64 * span + 50) / 100) as u32
    }
}

#[derive(Debug)]
enum DdcciReadError {
    Windows(windows_core::Error),
    /// Only read to be logged.
    InvalidRange(#[allow(dead_code)] DdcciBrightnessValues),
}

impl DdcciReadError {
    fn is_transient(&self) -> bool {
        matches!(self, Self::Windows(err) if ddcci::is_transient_error(err))
    }
}

/// Every connected monitor, `None` if they can't be enumerated.
fn scan_targets() -> Option<Vec<ScanTarget>> {
    let monitors = match Monitor::enumerate() {
        Ok(monitors) => monitors,
        Err(err) => {
            log::warn!("Failed to enumerate monitors for brightness: {err}");
            return None;
        }
    };
    Some(
        monitors
            .into_iter()
            .filter_map(|monitor| {
                let (id, name) = monitor.get_stable_info().ok()?;
                Some(ScanTarget { monitor, id, name })
            })
            .collect(),
    )
}

/// Returns `None` when no monitor exposes brightness through WMI (the usual case for
/// desktops with external displays), which is not an error.
fn wmi_query(wmi: &WMIConnection) -> Result<Option<Vec<WmiMonitorBrightness>>> {
    match wmi.query() {
        Ok(instances) => Ok(Some(instances)),
        Err(wmi::WMIError::HResultError { hres }) if hres == WBEM_E_NOT_SUPPORTED => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// WMI identifies the panels by PnP device, so each instance is paired with the monitor
/// scanning out to that device. Instances without a connected monitor (e.g. a panel still
/// cached by the provider) are skipped.
fn wmi_read(targets: &[ScanTarget]) -> Result<Vec<WmiPanel>> {
    let wmi = WMIConnection::with_namespace_path("ROOT\\WMI")?;
    let instances = wmi_query(&wmi)?.unwrap_or_default();
    if instances.is_empty() {
        return Ok(Vec::new());
    }

    let devices: Vec<(&ScanTarget, Vec<String>)> = targets
        .iter()
        .map(|target| {
            let paths = target.monitor.target_device_paths().unwrap_or_default();
            let ids = paths.iter().map(|p| pnp_id_from_device_path(p)).collect();
            (target, ids)
        })
        .collect();

    let mut found = Vec::new();
    for instance in instances {
        let device_id = pnp_id_from_wmi_instance(&instance.instance_name);
        let Some((target, _)) = devices.iter().find(|(_, ids)| ids.contains(&device_id)) else {
            log::debug!(
                "WMI brightness instance without a connected monitor: {}",
                instance.instance_name
            );
            continue;
        };
        log::debug!(
            "WMI brightness available on {} ({}): {}%",
            target.name,
            target.id,
            instance.current_brightness
        );
        found.push(WmiPanel {
            monitor_id: target.id.clone(),
            instance_name: instance.instance_name,
            percent: instance.current_brightness.min(100),
        });
    }
    Ok(found)
}

fn wmi_set(instance_name: &str, percent: u8) -> Result<()> {
    let wmi = WMIConnection::with_namespace_path("ROOT\\WMI")?;
    let instances = wmi.query::<WmiMonitorBrightnessMethods>()?;
    let obj = instances
        .into_iter()
        .find(|v| v.instance_name == instance_name)
        .ok_or("Instance not found")?;

    wmi.exec_instance_method::<WmiMonitorBrightnessMethods, ()>(
        obj.__path,
        "WmiSetBrightness",
        WmiSetBrightnessPayload {
            timeout: 0,
            brightness: percent,
        },
    )?;
    Ok(())
}

/// Reads the brightness of a panel and validates the answer. Panels that don't speak
/// DDC/CI fail the read; panels that answer nonsense are treated the same way, since
/// writing to them could leave the panel in a bad state. Caller must hold `DDCCI_LOCK`.
fn ddcci_read(
    handle: &PhysicalMonitorHandle,
) -> std::result::Result<DdcciBrightnessValues, DdcciReadError> {
    let values = handle
        .ddcci_get_brightness()
        .map_err(DdcciReadError::Windows)?;
    if values.max <= values.min || values.current < values.min || values.current > values.max {
        return Err(DdcciReadError::InvalidRange(values));
    }
    Ok(values)
}

/// PnP device instance id out of a device interface path:
/// `\\?\DISPLAY#BOE0900#4&10fd3ab1&0&UID265988#{e6f07b5f-...}` becomes
/// `DISPLAY\BOE0900\4&10FD3AB1&0&UID265988`.
fn pnp_id_from_device_path(path: &str) -> String {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    let path = path.split_once("#{").map_or(path, |(id, _guid)| id);
    path.replace('#', "\\").to_uppercase()
}

/// PnP device instance id out of a WMI instance name, which is the id plus an `_<index>`
/// suffix: `DISPLAY\BOE0900\4&10fd3ab1&0&UID265988_0` becomes
/// `DISPLAY\BOE0900\4&10FD3AB1&0&UID265988`.
fn pnp_id_from_wmi_instance(instance_name: &str) -> String {
    let id = match instance_name.rsplit_once('_') {
        Some((id, index)) if !index.is_empty() && index.bytes().all(|b| b.is_ascii_digit()) => id,
        _ => instance_name,
    };
    id.to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wmi_instance_matches_device_path() {
        let path =
            r"\\?\DISPLAY#BOE0900#4&10fd3ab1&0&UID265988#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        let instance = r"DISPLAY\BOE0900\4&10fd3ab1&0&UID265988_0";
        assert_eq!(
            pnp_id_from_device_path(path),
            r"DISPLAY\BOE0900\4&10FD3AB1&0&UID265988"
        );
        assert_eq!(
            pnp_id_from_wmi_instance(instance),
            pnp_id_from_device_path(path)
        );
    }

    #[test]
    fn ddcci_retries_are_bounded() {
        let failed = vec![MonitorId("A".to_string())];
        let mut delays = DDCCI_RETRY_DELAYS.iter();
        for delay in DDCCI_RETRY_DELAYS {
            let scan = DdcciScan::retry(failed.clone(), &mut delays).unwrap();
            assert_eq!(scan.delay, delay);
            assert_eq!(scan.only.as_ref(), Some(&failed));
        }
        assert_eq!(DdcciScan::retry(failed, &mut delays), None);
    }

    #[test]
    fn ddcci_is_not_read_again_without_failures() {
        assert_eq!(
            DdcciScan::retry(Vec::new(), &mut DDCCI_RETRY_DELAYS.iter()),
            None
        );
    }

    #[test]
    fn wmi_instance_without_index_is_kept() {
        assert_eq!(
            pnp_id_from_wmi_instance(r"DISPLAY\LGD_05E5\4&abc&0&UID8388688"),
            r"DISPLAY\LGD_05E5\4&ABC&0&UID8388688"
        );
    }
}
