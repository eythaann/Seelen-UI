use windows::{
    Devices::Enumeration::{DeviceInformation, DeviceInformationKind},
    Foundation::{IPropertyValue, PropertyType},
};
use windows_collections::IIterable;
use windows_core::{GUID, HSTRING, Interface};

use crate::{
    error::Result,
    windows_api::{DeviceEnumerator, describe_devnode_properties},
};

/// `DEVPKEY_Bluetooth_Battery`: battery level (0-100) published by the Bluetooth stack
/// (same value shown in Windows Settings).
const BATTERY_KEY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";

const AEP_CONTAINER_ID_KEY: &str = "System.Devices.Aep.ContainerId";
const CONTAINER_ID_KEY: &str = "System.Devices.ContainerId";

/// Reads the battery level of a bluetooth device and watches its changes.
pub struct BatteryReader {
    /// Id and kind of the bluetooth device information object (association endpoint)
    info_id: HSTRING,
    info_kind: DeviceInformationKind,
    /// Groups all the PnP nodes of the device
    container_id: Option<GUID>,
    /// Watches the PnP nodes of the container, `Updated` fires on battery changes
    watcher: Option<DeviceEnumerator>,
    /// Diagnostics are only logged once per device
    diagnosed: bool,
}

impl BatteryReader {
    pub fn new(info: &DeviceInformation) -> Self {
        let info_id = info.Id().unwrap_or_default();
        let info_kind = info
            .Kind()
            .unwrap_or(DeviceInformationKind::AssociationEndpoint);
        let container_id = get_container_id(&info_id, info_kind);
        Self {
            info_id,
            info_kind,
            container_id,
            watcher: None,
            diagnosed: false,
        }
    }

    /// Starts watching the battery of the device, `on_change` is called each time it may have changed.
    pub fn watch<F>(&mut self, on_change: F)
    where
        F: Fn() + Send + Sync + 'static,
    {
        if self.watcher.is_some() {
            return;
        }
        let Some(container_id) = &self.container_id else {
            return;
        };

        let result = DeviceEnumerator::new_with_options(
            container_aqs(container_id),
            &[BATTERY_KEY],
            DeviceInformationKind::Device,
            move |_event| on_change(),
        )
        .and_then(|watcher| {
            watcher.start()?;
            Ok(watcher)
        });

        match result {
            Ok(watcher) => self.watcher = Some(watcher),
            Err(err) => log::error!("Failed to watch bluetooth battery level: {err:?}"),
        }
    }

    /// Battery level of the device, `None` when disconnected or not reported.
    pub fn read(&mut self, connected: bool) -> Option<u8> {
        if !connected {
            return None;
        }

        let level = match self.query() {
            Ok(level) => level,
            Err(err) => {
                log::trace!("Failed to query bluetooth battery level: {err:?}");
                None
            }
        };
        log::trace!(
            "Bluetooth battery level for {} (container {:?}): {level:?}",
            self.info_id,
            self.container_id
        );

        if level.is_none() && !self.diagnosed {
            self.diagnosed = true;
            self.log_diagnostics();
        }
        level
    }

    fn query(&self) -> Result<Option<u8>> {
        // the association endpoint itself
        let info = DeviceInformation::CreateFromIdAsyncWithKindAndAdditionalProperties(
            &self.info_id,
            &properties_list(&[BATTERY_KEY]),
            self.info_kind,
        )?
        .join()?;
        if let Some(level) = read_battery(&info) {
            return Ok(Some(level));
        }

        // the PnP device nodes of the device
        let Some(container_id) = &self.container_id else {
            return Ok(None);
        };
        for node in find_container_nodes(container_id)? {
            if let Some(level) = read_battery(&node) {
                return Ok(Some(level));
            }
        }
        Ok(None)
    }

    // TODO: remove once the battery source of all device types is confirmed
    fn log_diagnostics(&self) {
        let Some(container_id) = &self.container_id else {
            log::debug!("[battery diag] {} has no container id", self.info_id);
            return;
        };
        let nodes = match find_container_nodes(container_id) {
            Ok(nodes) => nodes,
            Err(err) => {
                log::debug!("[battery diag] failed to list nodes of {container_id:?}: {err:?}");
                return;
            }
        };
        log::debug!(
            "[battery diag] {} (container {container_id:?}) has {} nodes",
            self.info_id,
            nodes.len()
        );
        for node in nodes {
            let Ok(instance_id) = node.Id() else {
                continue;
            };
            match describe_devnode_properties(&instance_id.to_string()) {
                Ok(lines) => {
                    log::debug!(
                        "[battery diag] node {instance_id}:\n  {}",
                        lines.join("\n  ")
                    )
                }
                Err(err) => log::debug!("[battery diag] node {instance_id}: {err:?}"),
            }
        }
    }
}

fn get_container_id(info_id: &HSTRING, kind: DeviceInformationKind) -> Option<GUID> {
    let result = (|| -> Result<Option<GUID>> {
        let info = DeviceInformation::CreateFromIdAsyncWithKindAndAdditionalProperties(
            info_id,
            &properties_list(&[AEP_CONTAINER_ID_KEY, CONTAINER_ID_KEY]),
            kind,
        )?
        .join()?;
        let properties = info.Properties()?;
        for key in [AEP_CONTAINER_ID_KEY, CONTAINER_ID_KEY] {
            let Some(value) = properties
                .Lookup(&key.into())
                .ok()
                .and_then(|v| v.cast::<IPropertyValue>().ok())
            else {
                continue;
            };
            if value.Type()? == PropertyType::Guid {
                return Ok(Some(value.GetGuid()?));
            }
        }
        Ok(None)
    })();

    result.unwrap_or_else(|err| {
        log::trace!("Failed to get bluetooth device container id: {err:?}");
        None
    })
}

fn find_container_nodes(container_id: &GUID) -> Result<Vec<DeviceInformation>> {
    let nodes = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
        &container_aqs(container_id).into(),
        &properties_list(&[BATTERY_KEY]),
        DeviceInformationKind::Device,
    )?
    .join()?;
    Ok(nodes.into_iter().collect())
}

fn read_battery(info: &DeviceInformation) -> Option<u8> {
    let value = info
        .Properties()
        .ok()?
        .Lookup(&BATTERY_KEY.into())
        .ok()?
        .cast::<IPropertyValue>()
        .ok()?;
    if value.Type().ok()? == PropertyType::UInt8 {
        return value.GetUInt8().ok().map(|level| level.min(100));
    }
    None
}

fn container_aqs(container_id: &GUID) -> String {
    format!("{CONTAINER_ID_KEY}:=\"{{{container_id:?}}}\"")
}

fn properties_list(keys: &[&str]) -> IIterable<HSTRING> {
    IIterable::from(keys.iter().map(|k| HSTRING::from(*k)).collect::<Vec<_>>())
}
