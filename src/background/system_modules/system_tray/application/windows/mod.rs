mod blink;
mod tray_hook_loader;
mod tray_icon;
mod util;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

use seelen_core::system_state::{SysTrayIcon, SystrayIconAction, WindowHandle, WindowIdentity};
use slu_ipc::messages::Win32TrayEvent;
use winreg::{
    RegKey,
    enums::{HKEY_CURRENT_USER, KEY_READ},
};

use crate::{
    error::Result,
    platform::{
        hook::{HookManager, WindowEvent},
        window::Window,
    },
    system_modules::system_tray::domain::{SystemTrayEvent, SystemTraySystem, TrayIconConfig},
    utils::lock_free::SyncHashMap,
    windows_api::WindowsApi,
};

use self::{tray_hook_loader::TrayHookLoader, tray_icon::SavedIconImage};

/// Settings Explorer keeps for the icons (Windows 11 only), read once to import them.
const NOTIFY_ICON_SETTINGS: &str = "Control Panel\\NotifyIconSettings";

type EventCallback = Box<dyn Fn(SystemTrayEvent) + Send + Sync>;

pub struct WindowsSystemTray {
    state: Arc<TrayState>,
    /// Injects the hook reporting the icons to the service. Dropping it removes the hook.
    _loader: Option<TrayHookLoader>,
}

impl SystemTraySystem for WindowsSystemTray {
    fn create() -> Self {
        Self {
            state: Arc::new(TrayState {
                icons: SyncHashMap::new(),
                owners: SyncHashMap::new(),
                images: SyncHashMap::new(),
                on_event: OnceLock::new(),
                blink_tx: OnceLock::new(),
            }),
            _loader: None,
        }
    }

    fn init<F>(&mut self, on_event: F) -> Result<()>
    where
        F: Fn(SystemTrayEvent) + Send + Sync + 'static,
    {
        let _ = self.state.on_event.set(Box::new(on_event));
        let _ = self
            .state
            .blink_tx
            .set(blink::spawn_blink_tracking(self.state.clone()));

        // Explorer drops the icons of dead windows without notifying the
        // hook, so react to the owner window being destroyed instead.
        // Also clear blinking once a window of the icon's app receives focus.
        let state = self.state.clone();
        HookManager::subscribe(move |(event, window)| match event {
            WindowEvent::Destroyed => state.on_window_destroyed(window.handle()),
            WindowEvent::Focused | WindowEvent::Foregrounded => {
                let target = if event == WindowEvent::Foregrounded {
                    Window::get_foregrounded()
                } else {
                    window
                };
                state.on_window_focused(&target);
            }
            _ => {}
        });

        log::trace!("Creating system tray hook loader");
        self._loader = Some(TrayHookLoader::new()?);
        Ok(())
    }

    fn handle_hook_event(&self, event: Win32TrayEvent) {
        self.state.handle_event(event);
    }

    fn prune_dead_icons(&self) -> bool {
        self.state.prune_dead_icons()
    }

    fn icons(&self) -> Vec<SysTrayIcon> {
        self.state.icons.values()
    }

    fn send_action(&self, session_id: &str, action: &SystrayIconAction) -> Result<()> {
        self.state.send_action(session_id, action)
    }

    fn legacy_icon_configs(&self) -> Result<Vec<TrayIconConfig>> {
        let settings = RegKey::predef(HKEY_CURRENT_USER).open_subkey(NOTIFY_ICON_SETTINGS)?;
        let order = get_registry_ui_order().unwrap_or_default();

        let mut entries: Vec<RegistryNotifyIcon> = settings
            .enum_keys()
            .flatten()
            .filter_map(|key| read_registry_notify_icon(&settings, &key).ok())
            .collect();
        entries.sort_by_key(|entry| {
            order
                .iter()
                .position(|key| *key == entry.key)
                .unwrap_or(usize::MAX)
        });

        let mut configs: Vec<TrayIconConfig> = Vec::with_capacity(entries.len());
        for entry in entries {
            let Some(key) =
                TrayIconConfig::key_for(&entry.executable_path, entry.icon_uid, entry.icon_guid)
            else {
                continue;
            };
            if configs.iter().any(|config| config.key == key) {
                continue;
            }
            configs.push(TrayIconConfig {
                key,
                is_promoted: entry.is_promoted,
            });
        }
        Ok(configs)
    }
}

/// Known icons, shared with the hook subscription.
pub(super) struct TrayState {
    /// Icons by their session id.
    icons: SyncHashMap<String, SysTrayIcon>,
    /// Process that owned each icon's window when it was registered, used to
    /// detect a recycled window handle.
    owners: SyncHashMap<String, u32>,
    /// Icon images already written to disk, by owner (see `image_owner_key`) and `HICON`.
    /// Apps like Task Manager switch between a few hidden icons on every update, so
    /// each `HICON` is converted and written only once.
    images: SyncHashMap<String, HashMap<isize, SavedIconImage>>,
    on_event: OnceLock<EventCallback>,
    blink_tx: OnceLock<crossbeam_channel::Sender<blink::BlinkMsg>>,
}

impl TrayState {
    fn notify_blink(&self, msg: blink::BlinkMsg) {
        if let Some(tx) = self.blink_tx.get() {
            let _ = tx.send(msg);
        }
    }

    fn set_icon_blinking(&self, session_id: &str, blinking: bool) {
        let changed = self.icons.with_lock(|icons| {
            let Some(icon) = icons.get_mut(session_id) else {
                return false;
            };
            if icon.is_blinking == blinking {
                return false;
            }
            icon.is_blinking = blinking;
            true
        });
        if changed {
            self.notify_changed();
        }
    }

    fn notify_changed(&self) {
        if let Some(on_event) = self.on_event.get() {
            on_event(SystemTrayEvent::Changed);
        }
    }

    /// Stops blinking on any icon belonging to a newly focused window/app.
    fn on_window_focused(&self, window: &Window) {
        let handle = window.handle();
        if handle == 0 {
            return;
        }
        let blinking: Vec<(String, Option<WindowIdentity>, PathBuf)> =
            self.icons.with_lock(|icons| {
                icons
                    .values()
                    .filter(|icon| icon.is_blinking)
                    .map(|icon| {
                        (
                            icon.session_id.clone(),
                            icon.window_handle,
                            icon.executable_path.clone(),
                        )
                    })
                    .collect()
            });
        if blinking.is_empty() {
            return;
        }
        let pid = window.process_id();
        let mut exe_path: Option<Option<PathBuf>> = None;
        for (session_id, icon_window, icon_exe) in blinking {
            let owner_pid = self.owners.get(&session_id, |owner_pid| *owner_pid);
            let matches_identity =
                icon_matches_window_identity(icon_window, owner_pid, handle, pid);
            let matches_exe = !matches_identity
                && !icon_exe.as_os_str().is_empty()
                && exe_path
                    .get_or_insert_with(|| window.exe_path().ok())
                    .as_ref()
                    .is_some_and(|path| paths_equal_case_insensitive(path, &icon_exe));
            if matches_identity || matches_exe {
                self.notify_blink(blink::BlinkMsg::Stop(session_id));
            }
        }
    }

    /// Drops the icons owned by a window that was just destroyed.
    fn on_window_destroyed(&self, address: WindowHandle) {
        let mut owns_icon = false;
        let mut blinking_ids = Vec::new();
        self.icons.with_lock(|icons| {
            for icon in icons.values() {
                if icon.window_handle.is_some_and(|w| w.handle == address) {
                    owns_icon = true;
                    if icon.is_blinking {
                        blinking_ids.push(icon.session_id.clone());
                    }
                }
            }
        });
        for id in blinking_ids {
            self.notify_blink(blink::BlinkMsg::Stop(id));
        }
        if owns_icon && self.prune_dead_icons() {
            self.notify_changed();
        }
    }

    /// Handles a tray event reported by the hook.
    fn handle_event(&self, event: Win32TrayEvent) {
        let changed = self.process_event(event).is_some();
        let pruned = self.prune_dead_icons();
        if changed || pruned {
            self.notify_changed();
        }
    }
}

/// Entry of an icon under `NotifyIconSettings`.
struct RegistryNotifyIcon {
    key: String,
    executable_path: PathBuf,
    icon_guid: Option<uuid::Uuid>,
    icon_uid: Option<u32>,
    is_promoted: bool,
}

fn read_registry_notify_icon(settings: &RegKey, key: &str) -> Result<RegistryNotifyIcon> {
    let regkey = settings.open_subkey_with_flags(key, KEY_READ)?;
    let path_with_guid: String = regkey.get_value("ExecutablePath")?;
    Ok(RegistryNotifyIcon {
        key: key.to_string(),
        executable_path: WindowsApi::resolve_guid_path(path_with_guid)?,
        icon_guid: regkey
            .get_value::<String, _>("IconGuid")
            .ok()
            .and_then(|guid| uuid::Uuid::parse_str(&guid).ok()),
        icon_uid: regkey.get_value("UID").ok(),
        is_promoted: regkey
            .get_value::<u32, _>("IsPromoted")
            .is_ok_and(|v| v != 0),
    })
}

/// Registry keys of the icons in the order they are displayed on the Win Taskbar and Win Tray Overflow.
fn get_registry_ui_order() -> Result<Vec<String>> {
    let settings = RegKey::predef(HKEY_CURRENT_USER).open_subkey(NOTIFY_ICON_SETTINGS)?;
    let list = settings.get_raw_value("UIOrderList")?.bytes;
    Ok(list
        .chunks_exact(8)
        .map(|chunk| {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(chunk);
            u64::from_le_bytes(bytes).to_string()
        })
        .collect())
}

fn icon_matches_window_identity(
    icon_window: Option<WindowIdentity>,
    owner_pid: Option<u32>,
    focused_handle: WindowHandle,
    focused_pid: u32,
) -> bool {
    if icon_window.is_some_and(|w| w.handle == focused_handle) {
        return true;
    }
    focused_pid != 0
        && (icon_window.is_some_and(|w| w.pid == focused_pid) || owner_pid == Some(focused_pid))
}

fn paths_equal_case_insensitive(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_matches_window_identity_by_handle_or_pid() {
        let identity = WindowIdentity {
            handle: 0x100,
            pid: 42,
            process_created_at: 1,
        };
        assert!(icon_matches_window_identity(
            Some(identity),
            Some(42),
            0x100,
            99
        ));
        assert!(icon_matches_window_identity(
            Some(identity),
            Some(42),
            0x200,
            42
        ));
        assert!(icon_matches_window_identity(None, Some(42), 0x200, 42));
        assert!(!icon_matches_window_identity(
            Some(identity),
            Some(42),
            0x200,
            77
        ));
        assert!(!icon_matches_window_identity(None, None, 0x200, 0));
    }

    #[test]
    fn paths_equal_case_insensitive_ignores_windows_casing() {
        assert!(paths_equal_case_insensitive(
            Path::new(r"C:\Program Files\Tencent\WeChat\WeChat.exe"),
            Path::new(r"c:\program files\tencent\wechat\wechat.exe")
        ));
        assert!(!paths_equal_case_insensitive(
            Path::new(r"C:\Apps\WeChat.exe"),
            Path::new(r"C:\Apps\WeCom.exe")
        ));
    }
}
