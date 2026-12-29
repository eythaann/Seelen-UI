use seelen_core::system_state::BluetoothDevice as SerializableBluetoothDevice;
use windows::{
    Devices::Bluetooth::{BluetoothLEDevice, GenericAttributeProfile::GattSession},
    Foundation::TypedEventHandler,
};

use crate::{
    error::{Result, ResultLogExt},
    system_modules::bluetooth::application::windows::{
        BluetoothDeviceType, RawBluetoothEvent, battery::BatteryReader, state::BluetoothState,
    },
};

pub struct BluetoothLEDeviceWrapper {
    pub(super) id: String,
    pub(super) raw: BluetoothLEDevice,
    pub(super) state: SerializableBluetoothDevice,
    battery: BatteryReader,
    /// Held to keep the BLE connection alive; None when disconnected.
    connection_session: Option<GattSession>,

    name_changed_token: i64,
    connection_status_changed_token: i64,
}

impl BluetoothLEDeviceWrapper {
    pub fn create(device_id: &str) -> Result<Self> {
        let device = BluetoothLEDevice::FromIdAsync(&device_id.into())?.join()?;

        let id = device_id.to_string();
        let name_changed_token =
            device.NameChanged(&TypedEventHandler::new(move |_src, _args| {
                BluetoothState::send(RawBluetoothEvent::DeviceUpdated(
                    id.clone(),
                    BluetoothDeviceType::LowEnergy,
                ));
                Ok(())
            }))?;

        let id = device_id.to_string();
        let connection_status_changed_token =
            device.ConnectionStatusChanged(&TypedEventHandler::new(move |_src, _args| {
                BluetoothState::send(RawBluetoothEvent::DeviceUpdated(
                    id.clone(),
                    BluetoothDeviceType::LowEnergy,
                ));
                Ok(())
            }))?;

        let info = device.DeviceInformation()?;
        let is_paired = info.Pairing().and_then(|p| p.IsPaired()).unwrap_or(false);
        let mut battery = BatteryReader::new(&info, is_paired);
        let state = Self::to_serializable(device_id, &device, &mut battery)?;

        let mut wrapper = Self {
            id: device_id.to_string(),
            state,
            battery,
            raw: device,
            connection_session: None,
            name_changed_token,
            connection_status_changed_token,
        };
        wrapper.watch_battery();
        Ok(wrapper)
    }

    pub fn refresh_state(&mut self) -> Result<()> {
        self.state = Self::to_serializable(&self.id, &self.raw, &mut self.battery)?;
        self.watch_battery();
        Ok(())
    }

    /// Paired devices are watched to keep their battery level updated.
    fn watch_battery(&mut self) {
        if !self.state.paired {
            return;
        }
        let id = self.id.clone();
        self.battery.watch(move || {
            BluetoothState::send(RawBluetoothEvent::DeviceUpdated(
                id.clone(),
                BluetoothDeviceType::LowEnergy,
            ));
        });
    }

    /// Connects by creating a GattSession with MaintainConnection=true.
    /// Windows keeps the BLE radio link alive as long as this session is held.
    pub fn connect(&mut self) -> Result<()> {
        let bt_id = self.raw.BluetoothDeviceId()?;
        let session = GattSession::FromDeviceIdAsync(&bt_id)?.join()?;
        session.SetMaintainConnection(true)?;
        self.connection_session = Some(session);
        Ok(())
    }

    /// Disconnects by releasing the GattSession, allowing the OS to drop the link.
    pub fn disconnect(&mut self) -> Result<()> {
        if let Some(session) = self.connection_session.take() {
            session.SetMaintainConnection(false).log_error();
            session.Close().log_error();
        }
        Ok(())
    }

    pub fn to_serializable(
        id: &str,
        device: &BluetoothLEDevice,
        battery: &mut BatteryReader,
    ) -> Result<SerializableBluetoothDevice> {
        use seelen_core::system_state::class_of_device_enums::BluetoothClass;
        use windows::Devices::Bluetooth::BluetoothConnectionStatus;

        let pairing_state = device.DeviceInformation()?.Pairing()?;

        let is_paired = pairing_state.IsPaired()?;
        if is_paired {
            battery.resolve_container_if_needed();
        }
        let is_connected = device.ConnectionStatus()? == BluetoothConnectionStatus::Connected;
        let appearance_raw = device.Appearance()?.RawValue()?;

        Ok(SerializableBluetoothDevice {
            id: id.to_owned(),
            name: device.Name()?.to_string(),
            address: device.BluetoothAddress()?,
            major_service_classes: Vec::new(),
            class: BluetoothClass::Uncategorized { minor: 0 },
            appearance: Some(appearance_raw.into()),
            connected: is_connected,
            paired: is_paired,
            can_pair: pairing_state.CanPair()?,
            can_disconnect: false,
            can_connect: is_paired && !is_connected,
            is_low_energy: true,
            class_raw: None,
            appearance_raw: Some(appearance_raw),
            battery_level: battery.read(is_paired && is_connected),
        })
    }
}

impl Drop for BluetoothLEDeviceWrapper {
    fn drop(&mut self) {
        if let Some(session) = self.connection_session.take() {
            session.SetMaintainConnection(false).log_error();
            session.Close().log_error();
        }
        if self.name_changed_token != 0 {
            self.raw
                .RemoveNameChanged(self.name_changed_token)
                .log_error();
        }
        if self.connection_status_changed_token != 0 {
            self.raw
                .RemoveConnectionStatusChanged(self.connection_status_changed_token)
                .log_error();
        }
        self.raw.Close().log_error();
    }
}
