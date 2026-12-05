// all this structs are based on official docs https://www.bluetooth.com/specifications/assigned-numbers
#[cfg(test)]
mod build_enums;

#[rustfmt::skip]
pub mod low_energy_enums;
#[rustfmt::skip]
pub mod class_of_device_enums;

use class_of_device_enums::{BluetoothClass, BluetoothMajorServiceClass};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export))]
pub struct BluetoothDevice {
    pub id: String,
    pub name: String,
    pub address: u64,
    pub major_service_classes: Vec<BluetoothMajorServiceClass>,
    pub class: BluetoothClass,
    /// only available for low energy devices
    pub appearance: Option<low_energy_enums::BLEAppearance>,
    pub connected: bool,
    pub paired: bool,
    pub can_pair: bool,
    pub can_disconnect: bool,
    pub can_connect: bool,
    pub is_low_energy: bool,
    /// Raw Class of Device value reported by the radio, only available for
    /// Classic (BR/EDR) devices. `class`/`major_service_classes` are decoded
    /// from this same value.
    pub class_raw: Option<u32>,
    /// Raw BLE Appearance value, only available for Low Energy devices.
    /// `appearance` is decoded from this same value.
    pub appearance_raw: Option<u16>,
    /// Battery level (0-100) as reported by the OS, only available while
    /// the device is connected and reports it.
    #[serde(default)]
    pub battery_level: Option<u8>,
}

impl BluetoothDevice {
    pub fn get_parts_of_class(class: u32) -> (Vec<BluetoothMajorServiceClass>, BluetoothClass) {
        let major_service_classes = BluetoothMajorServiceClass::from_bits(class >> 13);

        let major = ((class >> 8) & 0b11111) as u8; // 5 bits
        let minor = ((class >> 2) & 0b111111) as u8; // 6 bits
        let class = BluetoothClass::from_major_and_minor(major, minor);

        (major_service_classes, class)
    }
}

#[derive(Debug, Clone, Hash, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export))]
pub struct BluetoothDevicePairShowPinRequest {
    pub pin: String,
    pub confirmation_needed: bool,
}

#[derive(Debug, Clone, Hash, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(tag = "needs")]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export))]
pub enum DevicePairingNeededAction {
    /// No extra action is needed
    None,
    /// The user only needs to confirm the pairing
    ConfirmOnly,
    /// Should be displayed to the user to be inserted in the other device
    DisplayPin { pin: String },
    /// An input pin should be provided
    ProvidePin,
    /// Pin should be displayed to the user and confirm that is the same as the other device
    ConfirmPinMatch { pin: String },
    /// An input pin should be provided
    ProvidePasswordCredential,
    /// An input address should be provided
    ProvideAddress,
}

#[derive(Debug, Clone, Hash, Eq, PartialEq, Serialize, Deserialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export))]
pub struct DevicePairingAnswer {
    pub accept: bool,
    pub pin: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub address: Option<String>,
}
