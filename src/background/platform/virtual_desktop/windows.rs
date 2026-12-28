use crate::{error::Result, windows_api::virtual_desktop::RegistryVirtualDesktopManager};

use super::NativeVirtualDesktop;

pub fn list_native_virtual_desktops() -> Result<Vec<NativeVirtualDesktop>> {
    let desktops = RegistryVirtualDesktopManager::enum_virtual_desktops()?;
    let current_id = RegistryVirtualDesktopManager::current_virtual_desktops()
        .ok()
        .map(|d| d.id());

    Ok(desktops
        .into_iter()
        .map(|d| {
            let id = d.id();
            let is_current = current_id.as_deref() == Some(id.as_str());
            NativeVirtualDesktop {
                id,
                name: d.name().map(str::to_owned),
                is_current,
            }
        })
        .collect())
}
