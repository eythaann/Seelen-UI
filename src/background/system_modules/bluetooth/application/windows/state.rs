use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicU64, Ordering},
};

use arc_swap::ArcSwapOption;
use seelen_core::system_state::{
    BluetoothDevice as SerializableBluetoothDevice, DevicePairingAnswer, DevicePairingNeededAction,
};
use tokio::sync::mpsc;
use windows::{
    Devices::{
        Bluetooth::{BluetoothDevice, BluetoothLEDevice},
        Enumeration::{
            DeviceInformation, DeviceInformationCustomPairing, DevicePairingKinds,
            DevicePairingProtectionLevel, DevicePairingRequestedEventArgs, DevicePairingResult,
            DevicePairingResultStatus,
        },
    },
    Foundation::{Deferral, TypedEventHandler},
    Security::Credentials::PasswordCredential,
};
use windows_future::IAsyncOperation;

use crate::{
    error::{Result, ResultLogExt},
    event_manager, get_tokio_handle,
    utils::lock_free::SyncHashMap,
    windows_api::{DeviceEnumerator, DeviceEvent, DeviceId},
};

use super::{
    BluetoothDeviceType, RawBluetoothEvent, classic::BluetoothDeviceWrapper,
    low_energy::BluetoothLEDeviceWrapper,
};

// Pairing configuration constants
const PAIRING_REQUEST_TIMEOUT_SECS: u64 = 10;
const PAIRING_CONFIRMATION_MAX_RETRIES: u32 = 20;
const PAIRING_CONFIRMATION_RETRY_INTERVAL_MS: u64 = 500;

static BLUETOOTH_STATE: LazyLock<BluetoothState> = LazyLock::new(|| {
    let mut m = BluetoothState::create();
    m.initialize().log_error();
    m
});

pub struct BluetoothState {
    pub devices: SyncHashMap<DeviceId, BluetoothDeviceWrapper>,
    pub le_devices: SyncHashMap<DeviceId, BluetoothLEDeviceWrapper>,

    classic_enumerator: Option<DeviceEnumerator>,
    le_enumerator: Option<DeviceEnumerator>,

    // Discovery/scanning enumerators (unpaired devices)
    discovery_classic_enumerator: ArcSwapOption<DeviceEnumerator>,
    discovery_le_enumerator: ArcSwapOption<DeviceEnumerator>,
    scan_generation: AtomicU64,

    // Pairing state
    pending_pair_requests: SyncHashMap<DeviceId, PendingPairRequest>,
}

unsafe impl Send for BluetoothState {}
unsafe impl Sync for BluetoothState {}

event_manager!(BluetoothState, RawBluetoothEvent);

/// Helper function to map DeviceEvent to RawBluetoothEvent and handle it
fn handle_device_event(
    event: DeviceEvent,
    device_type: BluetoothDeviceType,
    discovery_generation: Option<u64>,
) {
    let bt_event = match event {
        DeviceEvent::Added(id) => {
            RawBluetoothEvent::DeviceAdded(id, device_type, discovery_generation)
        }
        DeviceEvent::Updated(id) => RawBluetoothEvent::DeviceUpdated(id, device_type),
        DeviceEvent::Removed(id) => RawBluetoothEvent::DeviceRemoved(id, device_type),
    };
    BluetoothState::send(bt_event);
}

#[allow(dead_code)]
impl BluetoothState {
    fn create() -> Self {
        Self {
            devices: SyncHashMap::new(),
            le_devices: SyncHashMap::new(),
            classic_enumerator: None,
            le_enumerator: None,
            discovery_classic_enumerator: ArcSwapOption::from(None),
            discovery_le_enumerator: ArcSwapOption::from(None),
            scan_generation: AtomicU64::new(0),
            pending_pair_requests: SyncHashMap::new(),
        }
    }

    fn initialize(&mut self) -> Result<()> {
        // Self subscription
        let eid = Self::subscribe(|event| Self::instance().on_event(&event).log_error());
        Self::set_event_handler_priority(&eid, 1);

        // Initialize Bluetooth classic devices enumerator
        let classic_enumerator =
            DeviceEnumerator::new(BluetoothDevice::GetDeviceSelector()?.to_string(), |event| {
                handle_device_event(event, BluetoothDeviceType::Classic, None)
            })?;

        // Start enumeration and get initial Bluetooth classic devices
        let classic_devices = classic_enumerator.start_blocking()?;
        let devices: Result<Vec<BluetoothDeviceWrapper>> = classic_devices
            .iter()
            .map(|device| {
                let id = device.Id()?.to_string();
                BluetoothDeviceWrapper::create(&id)
            })
            .collect();

        let devices_map: std::collections::HashMap<DeviceId, BluetoothDeviceWrapper> = devices?
            .into_iter()
            .map(|wrapper| (wrapper.id.clone(), wrapper))
            .collect();
        self.devices = SyncHashMap::from(devices_map);
        self.classic_enumerator = Some(classic_enumerator);

        // Initialize Bluetooth LE devices enumerator
        let le_enumerator = DeviceEnumerator::new(
            BluetoothLEDevice::GetDeviceSelector()?.to_string(),
            |event| handle_device_event(event, BluetoothDeviceType::LowEnergy, None),
        )?;

        // Start enumeration and get initial Bluetooth LE devices
        let le_devices = le_enumerator.start_blocking()?;
        let devices_le: Result<Vec<BluetoothLEDeviceWrapper>> = le_devices
            .iter()
            .map(|device| {
                let id = device.Id()?.to_string();
                BluetoothLEDeviceWrapper::create(&id)
            })
            .collect();

        let devices_le_map: std::collections::HashMap<DeviceId, BluetoothLEDeviceWrapper> =
            devices_le?
                .into_iter()
                .map(|wrapper| (wrapper.id.clone(), wrapper))
                .collect();
        self.le_devices = SyncHashMap::from(devices_le_map);
        self.le_enumerator = Some(le_enumerator);

        Ok(())
    }

    pub fn instance() -> &'static Self {
        &BLUETOOTH_STATE
    }

    fn on_event(&self, event: &RawBluetoothEvent) -> Result<()> {
        match event {
            RawBluetoothEvent::DeviceAdded(id, device_type, discovery_generation) => {
                // Ignore stale discovery events queued before scanning stopped or restarted (#2146).
                if let Some(event_gen) = *discovery_generation
                    && !should_accept_discovery_event(
                        self.is_scanning(),
                        self.scan_generation.load(Ordering::Acquire),
                        event_gen,
                    )
                {
                    return Ok(());
                }
                match device_type {
                    BluetoothDeviceType::Classic => {
                        let wrapper = BluetoothDeviceWrapper::create(id)?;
                        // Re-check under the map lock so stop_scanning() cannot race between
                        // wrapper creation and insertion. Drop rejected/replaced wrappers outside.
                        let dropped = self.devices.with_lock(|map| {
                            if let Some(event_gen) = *discovery_generation
                                && !should_accept_discovery_event(
                                    self.is_scanning(),
                                    self.scan_generation.load(Ordering::Acquire),
                                    event_gen,
                                )
                            {
                                return Some(wrapper);
                            }
                            map.insert(id.clone(), wrapper)
                        });
                        drop(dropped);
                    }
                    BluetoothDeviceType::LowEnergy => {
                        let wrapper = BluetoothLEDeviceWrapper::create(id)?;
                        let dropped = self.le_devices.with_lock(|map| {
                            if let Some(event_gen) = *discovery_generation
                                && !should_accept_discovery_event(
                                    self.is_scanning(),
                                    self.scan_generation.load(Ordering::Acquire),
                                    event_gen,
                                )
                            {
                                return Some(wrapper);
                            }
                            map.insert(id.clone(), wrapper)
                        });
                        drop(dropped);
                    }
                }
            }
            RawBluetoothEvent::DeviceUpdated(id, device_type) => match device_type {
                BluetoothDeviceType::Classic => {
                    self.devices.get(id, |device| {
                        device.refresh_state().log_error();
                    });
                }
                BluetoothDeviceType::LowEnergy => {
                    self.le_devices.get(id, |device| {
                        device.refresh_state().log_error();
                    });
                }
            },
            RawBluetoothEvent::DeviceRemoved(id, device_type) => {
                self.pending_pair_requests.remove(id);
                match device_type {
                    BluetoothDeviceType::Classic => {
                        self.devices.remove(id);
                    }
                    BluetoothDeviceType::LowEnergy => {
                        self.le_devices.remove(id);
                    }
                }
            }
            RawBluetoothEvent::DevicesChanged => {}
        }
        Ok(())
    }

    fn is_scanning(&self) -> bool {
        self.discovery_classic_enumerator.load().is_some()
            || self.discovery_le_enumerator.load().is_some()
    }

    pub fn get_classic_devices(&self) -> Vec<SerializableBluetoothDevice> {
        let mut devices = Vec::new();
        self.devices.for_each(|(_id, wrapper)| {
            devices.push(wrapper.state.clone());
        });
        devices
    }

    pub fn get_le_devices(&self) -> Vec<SerializableBluetoothDevice> {
        let mut devices = Vec::new();
        self.le_devices.for_each(|(_id, wrapper)| {
            devices.push(wrapper.state.clone());
        });
        devices
    }

    pub fn get_all_devices(&self) -> Vec<SerializableBluetoothDevice> {
        let mut devices = self.get_classic_devices();
        devices.extend(self.get_le_devices());
        devices
    }

    /// Start scanning for unpaired Bluetooth devices
    /// Uses GetDeviceSelectorFromPairingState(false) which automatically turns on system scanning
    pub fn start_scanning(&self) -> Result<()> {
        // If already scanning, do nothing
        if self.is_scanning() {
            return Ok(());
        }

        let scan_gen = self
            .scan_generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);

        // Store each watcher before start() so Added callbacks fired right as WinRT Start()
        // runs already observe is_scanning() == true (#2146).
        let classic_selector = BluetoothDevice::GetDeviceSelectorFromPairingState(false)?;
        let discovery_classic_enumerator = Arc::new(DeviceEnumerator::new(
            classic_selector.to_string(),
            move |event| handle_device_event(event, BluetoothDeviceType::Classic, Some(scan_gen)),
        )?);
        if self.scan_generation.load(Ordering::Acquire) != scan_gen {
            return Ok(());
        }
        self.discovery_classic_enumerator
            .store(Some(Arc::clone(&discovery_classic_enumerator)));
        if let Err(err) = discovery_classic_enumerator.start() {
            if self.scan_generation.load(Ordering::Acquire) == scan_gen {
                self.discovery_classic_enumerator.store(None);
            }
            return Err(err);
        }
        if self.scan_generation.load(Ordering::Acquire) != scan_gen {
            return Ok(());
        }

        // Start scanning for unpaired Bluetooth LE devices
        let le_selector = BluetoothLEDevice::GetDeviceSelectorFromPairingState(false)?;
        let discovery_le_enumerator = Arc::new(DeviceEnumerator::new(
            le_selector.to_string(),
            move |event| handle_device_event(event, BluetoothDeviceType::LowEnergy, Some(scan_gen)),
        )?);
        if self.scan_generation.load(Ordering::Acquire) != scan_gen {
            return Ok(());
        }
        self.discovery_le_enumerator
            .store(Some(Arc::clone(&discovery_le_enumerator)));
        if let Err(err) = discovery_le_enumerator.start() {
            if self.scan_generation.load(Ordering::Acquire) == scan_gen {
                self.discovery_classic_enumerator.store(None);
                self.discovery_le_enumerator.store(None);
            }
            return Err(err);
        }
        if self.scan_generation.load(Ordering::Acquire) != scan_gen {
            return Ok(());
        }

        Ok(())
    }

    /// Stop scanning for unpaired Bluetooth devices and drop cached unpaired device wrappers.
    pub fn stop_scanning(&self) -> Result<()> {
        // Advance generation and clear enumerators first so racing discovery events are rejected.
        self.scan_generation.fetch_add(1, Ordering::AcqRel);
        self.discovery_classic_enumerator.store(None);
        self.discovery_le_enumerator.store(None);

        let mut classic_entries = Vec::new();
        self.devices.for_each(|(id, wrapper)| {
            classic_entries.push((id.clone(), wrapper.state.paired));
        });
        let evict_classic = unpaired_ids_to_evict(&classic_entries, |id| {
            self.pending_pair_requests.contains_key(id)
        });

        let mut le_entries = Vec::new();
        self.le_devices.for_each(|(id, wrapper)| {
            le_entries.push((id.clone(), wrapper.state.paired));
        });
        let evict_le = unpaired_ids_to_evict(&le_entries, |id| {
            self.pending_pair_requests.contains_key(id)
        });

        let mut evicted = false;
        for id in evict_classic {
            if self.devices.remove(&id).is_some() {
                evicted = true;
            }
        }
        for id in evict_le {
            if self.le_devices.remove(&id).is_some() {
                evicted = true;
            }
        }
        if evicted {
            Self::send(RawBluetoothEvent::DevicesChanged);
        }

        Ok(())
    }

    /// Restart discovery if it was already active. The discovery watchers don't
    /// reliably resume finding devices on their own after the Bluetooth radio is
    /// turned off and back on, so recreate them from scratch when that happens.
    pub fn restart_scanning_if_active(&self) -> Result<()> {
        if self.discovery_classic_enumerator.load().is_none()
            && self.discovery_le_enumerator.load().is_none()
        {
            return Ok(());
        }
        self.stop_scanning()?;
        self.start_scanning()
    }

    /// Prepares a device for pairing by setting up event handlers and creating the pending request.
    /// Returns the mpsc receiver, pair handler, and protection level needed for pairing.
    fn prepare_pair_device(
        &self,
        device_id: &str,
    ) -> Result<(
        mpsc::Receiver<Result<DevicePairingNeededAction>>,
        DeviceInformationCustomPairing,
        DevicePairingProtectionLevel,
    )> {
        let device = DeviceInformation::CreateFromIdAsync(&device_id.into())?.join()?;
        let pairing = device.Pairing()?;

        if pairing.IsPaired()? {
            return Err("Device is already paired".into());
        }

        if !pairing.CanPair()? {
            return Err("Device cannot be paired".into());
        }

        let protection_level = pairing.ProtectionLevel()?;
        let pair_handler = pairing.Custom()?;

        let (tx, rx) = mpsc::channel::<Result<DevicePairingNeededAction>>(1);

        // Setup the pairing requested event handler
        let device_id_clone = device_id.to_string();
        let event_token =
            pair_handler.PairingRequested(&TypedEventHandler::new(move |_sender, args| {
                log::trace!("Pairing requested for device {}", device_id_clone);
                let result = Self::on_pair_request(args, device_id_clone.clone());
                let tx = tx.clone();
                get_tokio_handle().spawn(async move {
                    if let Err(e) = tx.send(result).await {
                        log::error!("Failed to send pairing result: {:?}", e);
                    }
                });
                Ok(())
            }))?;

        // Create initial pending request (will be updated by callback and after pairing)
        self.pending_pair_requests.upsert(
            device_id.to_string(),
            PendingPairRequest {
                handler: pair_handler.clone(),
                event_token,
                action: DevicePairingNeededAction::None,
                async_operation: None,
                request: None,
                deferral: None,
            },
        );

        Ok((rx, pair_handler, protection_level))
    }

    /// Starts the pairing process with the given device and waits for the action required.
    /// Returns the action needed from the user.
    async fn start_pairing(
        &self,
        device_id: &str,
        mut rx: mpsc::Receiver<Result<DevicePairingNeededAction>>,
        pair_handler: DeviceInformationCustomPairing,
        protection_level: DevicePairingProtectionLevel,
    ) -> Result<DevicePairingNeededAction> {
        log::trace!("Starting pairing for device {}", device_id);

        // Start the pairing async operation (but don't await it yet to avoid deadlock)
        // The operation will call the PairingRequested callback, which will send us the action
        let pair_async_op = pair_handler.PairWithProtectionLevelAsync(
            DevicePairingKinds::ConfirmOnly
                | DevicePairingKinds::DisplayPin
                | DevicePairingKinds::ProvidePin
                | DevicePairingKinds::ConfirmPinMatch
                | DevicePairingKinds::ProvidePasswordCredential
                | DevicePairingKinds::ProvideAddress,
            protection_level,
        )?;

        // Wait for the callback to determine what action is needed
        // This must happen BEFORE we await the pairing result to avoid deadlock
        // (the callback creates a Deferral that pauses the pairing operation)
        let action = tokio::time::timeout(
            std::time::Duration::from_secs(PAIRING_REQUEST_TIMEOUT_SECS),
            rx.recv(),
        )
        .await
        .map_err(|_| {
            format!(
                "Pairing request timed out after {} seconds",
                PAIRING_REQUEST_TIMEOUT_SECS
            )
        })?
        .ok_or("Pairing channel closed unexpectedly")??;

        // If no valid action is needed, pairing cannot proceed
        if action == DevicePairingNeededAction::None {
            return Err("Device pairing requires unsupported action".into());
        }

        // Store the async operation for later (will be awaited after user confirmation)
        self.pending_pair_requests.get(device_id, |pending| {
            pending.async_operation = Some(pair_async_op);
        });

        Ok(action)
    }

    /// Initiates pairing with a device and returns the action required from the user.
    /// The pending pairing state is stored internally until confirmed or cancelled.
    pub async fn request_pair_device(&self, device_id: &str) -> Result<DevicePairingNeededAction> {
        // Prepare the device for pairing
        let (rx, pair_handler, protection_level) = self.prepare_pair_device(device_id)?;

        // Start pairing and handle cleanup on failure
        match self
            .start_pairing(device_id, rx, pair_handler, protection_level)
            .await
        {
            Ok(action) => Ok(action),
            Err(e) => {
                // Clean up pending request if pairing failed
                self.pending_pair_requests.remove(device_id);
                Err(e)
            }
        }
    }

    /// Confirms or rejects a pending pairing request with user input.
    /// Completes the pairing process and returns the final status.
    pub async fn confirm_device_pairing(
        &self,
        device_id: &str,
        answer: DevicePairingAnswer,
    ) -> Result<DevicePairingResultStatus> {
        let Some(mut pending) = self.pending_pair_requests.remove(device_id) else {
            return Err(format!("No pending pairing request for device {device_id}").into());
        };

        let event_args = pending.request.as_ref().ok_or("Pairing args are null")?;

        // Extract the async operation before dropping pending
        let async_op = pending
            .async_operation
            .take()
            .ok_or("Pairing async operation is null")?;

        // Apply the user's answer to the pairing request
        if answer.accept {
            if let Some(pin) = answer.pin {
                event_args.AcceptWithPin(&pin.into())?;
            } else if let (Some(username), Some(password)) = (answer.username, answer.password) {
                let credential = PasswordCredential::CreatePasswordCredential(
                    &"".into(),
                    &username.into(),
                    &password.into(),
                )?;
                event_args.AcceptWithPasswordCredential(&credential)?;
            } else if let Some(address) = answer.address {
                event_args.AcceptWithAddress(&address.into())?;
            } else {
                event_args.Accept()?;
            }
        }

        // Drop the pending request, which completes the deferral and allows pairing to proceed
        drop(pending);

        // NOW we can await the pairing result (after deferral.Complete() was called in Drop)
        let result = async_op.await?;
        log::trace!("Pairing result for device {}: {:?}", device_id, result);

        // Wait for pairing to complete (for DisplayPin/ConfirmPinMatch, the other device must confirm too)
        if answer.accept {
            let mut paired = false;
            for i in 0..PAIRING_CONFIRMATION_MAX_RETRIES {
                if result.Status()? == DevicePairingResultStatus::Paired {
                    log::info!(
                        "Pairing confirmed for device {} after {} attempts",
                        device_id,
                        i + 1
                    );
                    paired = true;
                    break;
                }

                tokio::time::sleep(std::time::Duration::from_millis(
                    PAIRING_CONFIRMATION_RETRY_INTERVAL_MS,
                ))
                .await;
            }

            if !paired {
                log::warn!(
                    "Pairing polling completed for device {} without confirmation. Cancelling pairing.",
                    device_id
                );
            }
        }

        Ok(result.Status()?)
    }

    /// Handles the pairing requested callback from Windows.
    /// Determines what action is needed and updates the pending request.
    fn on_pair_request(
        request: windows_core::Ref<DevicePairingRequestedEventArgs>,
        device_id: String,
    ) -> Result<DevicePairingNeededAction> {
        let Some(request) = request.as_ref() else {
            return Err(format!("Pairing args are null for device {}", device_id).into());
        };

        let kind = request.PairingKind()?;
        log::trace!("Pairing kind for device {}: {:?}", device_id, kind);

        // Determine what action is needed from the user based on pairing kind
        let action = match kind {
            DevicePairingKinds::None => DevicePairingNeededAction::None,
            DevicePairingKinds::ConfirmOnly => DevicePairingNeededAction::ConfirmOnly,
            DevicePairingKinds::DisplayPin => {
                let pin = request.Pin()?.to_string();
                DevicePairingNeededAction::DisplayPin { pin }
            }
            DevicePairingKinds::ProvidePin => DevicePairingNeededAction::ProvidePin,
            DevicePairingKinds::ConfirmPinMatch => {
                let pin = request.Pin()?.to_string();
                DevicePairingNeededAction::ConfirmPinMatch { pin }
            }
            DevicePairingKinds::ProvidePasswordCredential => {
                DevicePairingNeededAction::ProvidePasswordCredential
            }
            DevicePairingKinds::ProvideAddress => DevicePairingNeededAction::ProvideAddress,
            _ => {
                log::warn!("Unsupported pairing kind for device {device_id}: {kind:?}");
                DevicePairingNeededAction::None
            }
        };

        if action != DevicePairingNeededAction::None {
            Self::instance()
                .pending_pair_requests
                .get(&device_id, |pending| {
                    pending.action = action.clone();
                    pending.request = Some(request.clone());
                    // The deferral makes the pairing operation wait until user confirmation
                    pending.deferral = request.GetDeferral().ok();
                });
        }

        Ok(action)
    }

    /// Disconnects a paired device without unpairing it.
    pub fn disconnect_device(&self, device_id: &str) -> Result<()> {
        // BLE: release GattSession — lock is held only briefly to take the session
        if self
            .le_devices
            .get(device_id, |device| device.disconnect().log_error())
            .is_some()
        {
            return Ok(());
        }

        // Classic BT: extract address first (releases lock), then send IOCTL outside the lock
        // to prevent deadlock if ConnectionStatusChanged fires while we hold the mutex
        if let Some(address) = self
            .devices
            .get(device_id, |d| d.raw.BluetoothAddress().ok())
        {
            let address = address.ok_or("Failed to get device address")?;
            super::classic::disconnect_via_ioctl(address)?;
            match BluetoothDeviceWrapper::create(device_id) {
                Ok(new_wrapper) => {
                    self.devices.upsert(device_id.to_string(), new_wrapper);
                }
                Err(e) => log::warn!("Failed to recreate BT classic device after disconnect: {e}"),
            }
            return Ok(());
        }

        Err(format!("Device not found: {}", device_id).into())
    }

    /// Reconnects a paired but disconnected device.
    pub fn connect_device(&self, device_id: &str) -> Result<()> {
        // BLE: create a GattSession with MaintainConnection=true — lock is held only briefly
        if self
            .le_devices
            .get(device_id, |device| device.connect().log_error())
            .is_some()
        {
            return Ok(());
        }

        // Classic BT: extract address first (releases lock), then call BluetoothSetServiceState
        // outside the lock to prevent deadlock from the synchronous ConnectionStatusChanged event
        if let Some(address) = self.devices.get(device_id, |d| d.state.address) {
            super::classic::connect_via_service_state(address)?;
            return Ok(());
        }

        Err(format!("Device not found: {}", device_id).into())
    }

    pub fn release(&mut self) {
        // Device enumerators are automatically stopped via Drop trait
        self.devices.clear();
        self.le_devices.clear();
        self.stop_scanning().log_error();
    }
}

pub struct PendingPairRequest {
    /// Custom pairing interface for the device
    pub handler: DeviceInformationCustomPairing,
    /// Event handler token to remove on cleanup
    pub event_token: i64,
    /// Action required from the user
    pub action: DevicePairingNeededAction,
    /// Pairing async operation (to be awaited after user confirmation)
    pub async_operation: Option<IAsyncOperation<DevicePairingResult>>,
    /// Event arguments from the pairing callback
    pub request: Option<DevicePairingRequestedEventArgs>,
    /// Deferral to control async pairing flow (present if user input is needed)
    pub deferral: Option<Deferral>,
}

impl Drop for PendingPairRequest {
    fn drop(&mut self) {
        if let Some(deferral) = &self.deferral {
            let _ = deferral.Complete();
        }
        let _ = self.handler.RemovePairingRequested(self.event_token);
    }
}

/// Returns whether a discovery `DeviceAdded` event still belongs to the active scan session.
fn should_accept_discovery_event(is_scanning: bool, current_gen: u64, event_gen: u64) -> bool {
    is_scanning && current_gen == event_gen
}

/// Returns the ids of unpaired devices that can be evicted once scanning stops, keeping any
/// device with an in-flight pairing request.
fn unpaired_ids_to_evict(
    devices: &[(DeviceId, bool)],
    has_pending_pair: impl Fn(&str) -> bool,
) -> Vec<DeviceId> {
    devices
        .iter()
        .filter(|(id, paired)| !*paired && !has_pending_pair(id))
        .map(|(id, _)| id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{should_accept_discovery_event, unpaired_ids_to_evict};

    #[test]
    fn evicts_only_unpaired_devices_without_pending_pair_request() {
        let devices = vec![
            ("paired".to_string(), true),
            ("unpaired-idle".to_string(), false),
            ("unpaired-pairing".to_string(), false),
        ];
        let evicted = unpaired_ids_to_evict(&devices, |id| id == "unpaired-pairing");
        assert_eq!(evicted, vec!["unpaired-idle".to_string()]);
    }

    #[test]
    fn returns_empty_when_all_devices_are_paired() {
        let devices = vec![("a".to_string(), true), ("b".to_string(), true)];
        assert!(unpaired_ids_to_evict(&devices, |_| false).is_empty());
    }

    #[test]
    fn accepts_only_active_matching_scan_generation() {
        assert!(should_accept_discovery_event(true, 3, 3));
        assert!(!should_accept_discovery_event(false, 3, 3));
        assert!(!should_accept_discovery_event(true, 4, 3));
    }
}
