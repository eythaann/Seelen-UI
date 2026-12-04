use std::{
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use seelen_core::system_state::{SysTrayIcon, SystrayIconAction, WindowHandle, WindowIdentity};
use windows::Win32::{
    Foundation::{HWND, LPARAM, WPARAM},
    UI::{
        Controls::{WM_MOUSEHOVER, WM_MOUSELEAVE},
        Shell::{NIN_POPUPCLOSE, NIN_POPUPOPEN, NIN_SELECT},
        WindowsAndMessaging::{
            AllowSetForegroundWindow, GetWindowThreadProcessId, HICON, SendNotifyMessageW,
            WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
            WM_MBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP,
        },
    },
};

use crate::{
    error::ResultLogExt,
    platform::window::Window,
    system_modules::system_tray::{
        application::windows::{TrayState, util::Util},
        domain::TrayIconConfig,
    },
    utils::{atomic_write_file, constants::SEELEN_COMMON},
    windows_api::{WindowsApi, icon::convert_hicon_to_rgba_image},
};
use slu_ipc::messages::{IconEventData, TrayIconPatch, Win32TrayEvent};

const ICON_VERSIONS_FILE: &str = "tray_icon_versions.json";

/// Events that can be emitted by `Systray`.
#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(clippy::enum_variant_names)]
pub enum SystrayEvent {
    IconAdd(SysTrayIcon),
    IconUpdate(SysTrayIcon),
    /// session id of the removed icon
    IconRemove(String),
}

impl TrayState {
    /// Finds the icon the hook data refers to, by guid or by (window handle + uid),
    /// which is how the shell identifies icons during the session.
    fn find_stored_icon(&self, icon_data: &IconEventData) -> Option<SysTrayIcon> {
        self.icons.with_lock(|icons| {
            icons
                .values()
                .find(|icon| match icon_data.guid {
                    Some(guid) => icon.guid == Some(guid),
                    None => {
                        icon_data.window_handle.is_some()
                            && icon_data.uid.is_some()
                            && icon.window_handle.map(|w| w.handle) == icon_data.window_handle
                            && icon.uid == icon_data.uid
                    }
                })
                .cloned()
        })
    }

    /// Removes icons whose owner window no longer exists.
    ///
    /// When a process dies without calling `NIM_DELETE` (crash, forced kill,
    /// in-place update), Explorer drops its icons internally, so the hook never
    /// sees an `IconRemove` for them and they would stay here forever.
    ///
    /// Returns `true` if any icon was removed.
    pub fn prune_dead_icons(&self) -> bool {
        let mut removed = Vec::new();
        self.icons.retain(|(id, icon)| {
            let alive = icon
                .window_handle
                .is_none_or(|handle| self.is_owner_alive(id, handle.handle));
            if !alive {
                log::trace!("Tray icon removed, its window no longer exists: {}", id);
                removed.push(id.clone());
            }
            alive
        });
        for id in &removed {
            self.owners.remove(id);
        }
        if removed.is_empty() {
            return false;
        }
        self.release_unused_images();
        true
    }

    /// Loads previously observed v3/v4 icon protocol versions from disk.
    ///
    /// Versions are populated as apps send `NIM_SETVERSION` while Seelen is running, and
    /// restored only when an already-running icon is later rediscovered via `NIM_MODIFY`.
    pub(super) fn init_version_cache(&self) {
        let path = self
            .version_cache_path
            .get_or_init(default_version_cache_path);
        let versions = load_icon_versions(path);
        self.icon_versions.with_lock(|cached| *cached = versions);
    }

    fn cached_version(
        &self,
        executable_path: &Path,
        uid: Option<u32>,
        guid: Option<uuid::Uuid>,
    ) -> Option<u32> {
        let key = version_cache_key(executable_path, uid, guid)?;
        self.icon_versions.get(&key, |v| *v)
    }

    fn remember_version(
        &self,
        executable_path: &Path,
        uid: Option<u32>,
        guid: Option<uuid::Uuid>,
        version: u32,
    ) {
        let Some(key) = version_cache_key(executable_path, uid, guid) else {
            return;
        };
        let snapshot = self.icon_versions.with_lock(|cached| {
            if matches!(version, 3 | 4) {
                if cached.get(&key) == Some(&version) {
                    return None;
                }
                cached.insert(key, version);
                Some(cached.clone())
            } else {
                // Explicit `NIM_SETVERSION` below v3 invalidates any previously cached v3/v4.
                cached.remove(&key).map(|_| cached.clone())
            }
        });
        if let Some(snapshot) = snapshot {
            let path = self
                .version_cache_path
                .get_or_init(default_version_cache_path);
            save_icon_versions(path, &snapshot);
        }
    }

    /// Image of the icon handle, converted and written to disk only the first time
    /// it is seen for the owner.
    fn icon_image(&self, owner_key: &str, icon_handle: isize) -> Option<SavedIconImage> {
        if let Some(image) = self
            .images
            .get(owner_key, |images| images.get(&icon_handle).cloned())
            .flatten()
        {
            return Some(image);
        }

        let image = save_icon_image(owner_key, icon_handle)?;
        self.images.with_lock(|images| {
            images
                .entry(owner_key.to_string())
                .or_default()
                .insert(icon_handle, image.clone());
        });
        Some(image)
    }

    /// Drops (and deletes from disk) the cached images of owners that no longer have icons.
    fn release_unused_images(&self) {
        let owners: HashSet<String> = self
            .icons
            .map(|(id, icon)| image_owner_key(icon.window_handle, id))
            .into_iter()
            .collect();
        let mut released = Vec::new();
        self.images.retain(|(owner, images)| {
            let keep = owners.contains(owner);
            if !keep {
                released.extend(images.drain().map(|(_, image)| image.path));
            }
            keep
        });
        for path in released {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Whether the icon's window still exists and still belongs to the process
    /// that registered the icon (window handles can be recycled).
    fn is_owner_alive(&self, session_id: &str, handle: WindowHandle) -> bool {
        if !WindowsApi::is_window(HWND(handle as _)) {
            return false;
        }
        match self.owners.get(session_id, |pid| *pid) {
            Some(pid) => window_pid(handle) == Some(pid),
            None => true,
        }
    }

    /// Remembers which process owns the icon's window.
    fn track_owner(&self, session_id: &str, handle: WindowHandle) {
        match window_pid(handle) {
            Some(pid) => {
                self.owners.upsert(session_id.to_string(), pid);
            }
            None => {
                self.owners.remove(session_id);
            }
        }
    }

    /// Handles an event from the `Systray`.
    ///
    /// Returns `None` if the event should be ignored (e.g. if an icon that
    /// doesn't exist was removed).
    pub(super) fn process_event(&self, event: Win32TrayEvent) -> Option<SystrayEvent> {
        match event {
            Win32TrayEvent::IconAdd { data } => self.process_nim_add(&data),
            Win32TrayEvent::IconUpdate { patch } => self.process_nim_update(&patch),
            Win32TrayEvent::IconRemove { data } => self.process_nim_delete(&data),
        }
    }

    /// `NIM_ADD`: registers a new icon. Apps re-add their icons when they receive
    /// `TaskbarCreated`, so an already stored icon is updated instead.
    fn process_nim_add(&self, icon_data: &IconEventData) -> Option<SystrayEvent> {
        if let Some(stored) = self.find_stored_icon(icon_data) {
            return self.update_stored_icon(stored, &TrayIconPatch::from(icon_data.clone()), false);
        }
        self.store_new_icon(icon_data, false)
    }

    /// `NIM_MODIFY` / `NIM_SETVERSION`: patches a known icon. An unknown icon was added
    /// before the hook was installed (e.g. shell icons or apps ignoring `TaskbarCreated`),
    /// so it is rediscovered here and may restore its cached protocol version.
    fn process_nim_update(&self, patch: &TrayIconPatch) -> Option<SystrayEvent> {
        let icon_data = &IconEventData::from(patch.clone());
        if let Some(stored) = self.find_stored_icon(icon_data) {
            return self.update_stored_icon(stored, patch, true);
        }
        self.store_new_icon(icon_data, true)
    }

    /// `NIM_DELETE`: removes the icon.
    fn process_nim_delete(&self, icon_data: &IconEventData) -> Option<SystrayEvent> {
        let session_id = self.find_stored_icon(icon_data)?.session_id;
        log::trace!("Tray icon removed: {}", session_id);
        self.icons.remove(&session_id);
        self.owners.remove(&session_id);
        self.release_unused_images();
        Some(SystrayEvent::IconRemove(session_id))
    }

    /// Applies the fields declared by the patch over the stored icon, the others are kept.
    /// Returns `None` if nothing changed.
    fn update_stored_icon(
        &self,
        mut icon: SysTrayIcon,
        patch: &TrayIconPatch,
        remember_version: bool,
    ) -> Option<SystrayEvent> {
        if remember_version && let Some(version) = patch.version {
            self.remember_version(
                &icon.executable_path,
                patch.uid.or(icon.uid),
                patch.guid.or(icon.guid),
                version,
            );
        }

        let mut icon_data = patch.clone();
        // a cleared tooltip falls back to the app name, as on creation
        if icon_data.tooltip.as_ref().is_some_and(|t| t.is_empty()) {
            let window_handle = icon_data
                .window_handle
                .or(icon.window_handle.map(|w| w.handle));
            icon_data.tooltip = Some(app_name(window_handle).unwrap_or_default());
        }
        let icon_data = &icon_data;

        if !has_change(&icon, icon_data) {
            return None;
        }

        if let Some(uid) = icon_data.uid {
            icon.uid = Some(uid);
        }

        if let Some(window_handle) = icon_data.window_handle
            && icon.window_handle.map(|w| w.handle) != Some(window_handle)
        {
            icon.window_handle = Some(Window::from(window_handle).id());
            self.track_owner(&icon.session_id, window_handle);
        }

        if let Some(guid) = icon_data.guid {
            icon.guid = Some(guid);
        }

        if let Some(tooltip) = &icon_data.tooltip {
            icon.tooltip = tooltip.clone();
        }

        // Avoid re-reading the icon image if it's the same as the existing icon.
        if let Some(icon_handle) = icon_data.icon_handle
            && icon.icon_handle != Some(icon_handle)
            && let Some(image) = self.icon_image(
                &image_owner_key(icon.window_handle, &icon.session_id),
                icon_handle,
            )
        {
            icon.icon_handle = Some(icon_handle);
            icon.icon_image_hash = Some(image.hash);
            icon.icon_path = Some(image.path);
            icon.is_glyph = image.is_glyph;
        }

        if let Some(callback_message) = icon_data.callback_message {
            icon.callback_message = Some(callback_message);
        }

        if let Some(version) = icon_data.version {
            icon.version = Some(version);
        }

        if let Some(is_visible) = icon_data.is_visible {
            icon.is_visible = is_visible;
        }

        self.icons.upsert(icon.session_id.clone(), icon.clone());
        Some(SystrayEvent::IconUpdate(icon))
    }

    /// Stores an icon seen for the first time.
    ///
    /// `is_rediscovered` is `true` when the icon was first observed through `NIM_MODIFY` or
    /// `NIM_SETVERSION` (already running before Seelen started) and `false` for a fresh
    /// `NIM_ADD`, which begins on the legacy protocol until the app sends `NIM_SETVERSION`.
    fn store_new_icon(
        &self,
        icon_data: &IconEventData,
        is_rediscovered: bool,
    ) -> Option<SystrayEvent> {
        // Skip icons that cannot be identified.
        let session_id = session_identity(icon_data)?;
        let executable_path = window_program_path(icon_data).unwrap_or_default();
        log::trace!("Tray icon added: {session_id} ({executable_path:?})");

        let version = if is_rediscovered {
            if let Some(live_version) = icon_data.version {
                self.remember_version(
                    &executable_path,
                    icon_data.uid,
                    icon_data.guid,
                    live_version,
                );
                Some(live_version)
            } else {
                self.cached_version(&executable_path, icon_data.uid, icon_data.guid)
            }
        } else {
            icon_data.version
        };

        let window_handle = icon_data.window_handle.map(|h| Window::from(h).id());
        let image = icon_data.icon_handle.and_then(|handle| {
            self.icon_image(&image_owner_key(window_handle, &session_id), handle)
        });

        let icon = SysTrayIcon {
            session_id,
            // the user settings are applied by the manager
            key: None,
            executable_path,
            uid: icon_data.uid,
            window_handle,
            guid: icon_data.guid,
            // icons without tooltip are named after their app
            tooltip: icon_data
                .tooltip
                .clone()
                .filter(|tooltip| !tooltip.is_empty())
                .or_else(|| app_name(icon_data.window_handle))
                .unwrap_or_default(),
            icon_handle: icon_data.icon_handle,
            icon_image_hash: image.as_ref().map(|image| image.hash.clone()),
            icon_path: image.as_ref().map(|image| image.path.clone()),
            is_glyph: image.is_some_and(|image| image.is_glyph),
            callback_message: icon_data.callback_message,
            version,
            // an icon added without state is visible
            is_visible: icon_data.is_visible.unwrap_or(true),
            is_promoted: false,
        };

        if let Some(window_handle) = icon.window_handle {
            self.track_owner(&icon.session_id, window_handle.handle);
        }
        self.icons.upsert(icon.session_id.clone(), icon.clone());
        Some(SystrayEvent::IconAdd(icon))
    }

    /// Sends an action to the systray icon.
    pub fn send_action(&self, session_id: &str, action: &SystrayIconAction) -> crate::Result<()> {
        log::trace!("Sending icon action: {:?} to: {}", action, session_id);
        let icon = self
            .icons
            .get(session_id, |v| v.clone())
            .ok_or("Icon not found")?;

        // Early return if we don't have the required fields.
        let window_handle = icon
            .window_handle
            .ok_or("Inoperable icon, missing window handle")?
            .handle;
        let uid = icon.uid.ok_or("Inoperable icon, missing uid")?;
        let callback = icon
            .callback_message
            .ok_or("Inoperable icon, missing callback")?;

        if !self.is_owner_alive(&icon.session_id, window_handle) {
            // The owner died without removing its icon, drop it (Explorer does
            // the same when the mouse passes over a dead icon).
            if self.prune_dead_icons() {
                self.notify_changed();
            }
            return Ok(());
        }

        let is_mouse_click = matches!(
            action,
            SystrayIconAction::LeftClick
                | SystrayIconAction::LeftDoubleClick
                | SystrayIconAction::RightClick
                | SystrayIconAction::MiddleClick
        );

        // For mouse clicks, there is often a menu that appears after the
        // click. Allow the notify icon to gain focus so that the menu can be
        // dismissed after clicking outside.
        if is_mouse_click {
            let mut proc_id = u32::default();
            unsafe { GetWindowThreadProcessId(HWND(window_handle as _), Some(&mut proc_id)) };
            let _ = unsafe { AllowSetForegroundWindow(proc_id) };
        }

        let wm_messages = match action {
            SystrayIconAction::LeftClick => vec![WM_LBUTTONDOWN, WM_LBUTTONUP],
            SystrayIconAction::LeftDoubleClick => vec![WM_LBUTTONDBLCLK, WM_LBUTTONUP],
            SystrayIconAction::RightClick => {
                vec![WM_RBUTTONDOWN, WM_RBUTTONUP]
            }
            SystrayIconAction::MiddleClick => {
                vec![WM_MBUTTONDOWN, WM_MBUTTONUP]
            }
            SystrayIconAction::HoverEnter => vec![WM_MOUSEHOVER],
            SystrayIconAction::HoverLeave => vec![WM_MOUSELEAVE],
            SystrayIconAction::HoverMove => vec![WM_MOUSEMOVE],
        };

        for wm_message in wm_messages {
            Self::notify_icon(window_handle, callback, uid, icon.version, wm_message)?;
        }

        // Additional messages are sent for version 4 and above. Explorer sends
        // these for version 3 as well though, so we do the same.
        // Ref: https://learn.microsoft.com/en-us/windows/win32/api/shellapi/nf-shellapi-shell_notifyicona#remarks
        if icon.version.is_some_and(|version| version >= 3) {
            let v3_message = match action {
                SystrayIconAction::HoverEnter => NIN_POPUPOPEN,
                SystrayIconAction::HoverLeave => NIN_POPUPCLOSE,
                SystrayIconAction::LeftClick => NIN_SELECT,
                SystrayIconAction::RightClick => WM_CONTEXTMENU,
                _ => return Ok(()),
            };

            Self::notify_icon(window_handle, callback, uid, icon.version, v3_message)?;
        }

        Ok(())
    }

    /// Sends a message to the systray icon window.
    fn notify_icon(
        window_handle: WindowHandle,
        callback: u32,
        uid: u32,
        version: Option<u32>,
        message: u32,
    ) -> crate::Result<()> {
        // The wparam is the mouse position for version > 3 (with the low and
        // high word being the x and y-coordinates respectively), and the UID
        // for version <= 3.
        let wparam = if version.is_some_and(|version| version > 3) {
            let cursor_pos = Util::cursor_position()?;
            Util::pack_u32(cursor_pos.0 as u16, cursor_pos.1 as u16)
        } else {
            uid
        };

        // The high word for the lparam is the UID for version > 3, and 0 for
        // version <= 3. The low word is always the message.
        let lparam = if version.is_some_and(|version| version > 3) {
            Util::pack_u32(message as u16, uid as u16)
        } else {
            Util::pack_u32(message as u16, 0)
        };

        unsafe {
            SendNotifyMessageW(
                HWND(window_handle as _),
                callback,
                WPARAM(wparam as _),
                LPARAM(lparam as _),
            )
        }?;

        Ok(())
    }
}

/// Icon image written to disk by `save_icon_image`.
#[derive(Clone)]
pub(super) struct SavedIconImage {
    hash: String,
    path: PathBuf,
    is_glyph: bool,
}

/// Returns the id of the process that owns the window, if it exists.
fn window_pid(handle: WindowHandle) -> Option<u32> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(HWND(handle as _), Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

/// Display name of the app owning the window, used as tooltip of icons without one.
fn app_name(window_handle: Option<WindowHandle>) -> Option<String> {
    Window::from(window_handle?).app_display_name().ok()
}

/// Executable of the process that owns the icon's window.
fn window_program_path(icon_data: &IconEventData) -> Option<PathBuf> {
    icon_data
        .window_handle
        .and_then(|handle| Window::from(handle).exe_path().ok_logged())
}

/// Key the icon images are cached and named by: the owner window identity, as
/// `HICON` handles are only unique per process lifetime, or the session id for
/// icons without window.
fn image_owner_key(window: Option<WindowIdentity>, session_id: &str) -> String {
    match window {
        Some(window) => window.to_string(),
        None => session_id.to_string(),
    }
}

/// Saves the icon image as png in the temp dir, unless it is already there.
fn save_icon_image(owner_key: &str, icon_handle: isize) -> Option<SavedIconImage> {
    let img = convert_hicon_to_rgba_image(&HICON(icon_handle as _)).ok()?;
    let path = SEELEN_COMMON
        .app_temp_dir()
        .join(format!("{owner_key}__{:x}.png", icon_handle as usize));
    if !path.exists() {
        img.save(&path).ok_logged()?;
    }
    Some(SavedIconImage {
        hash: image_to_hash(&img),
        path,
        is_glyph: is_glyph_image(&img),
    })
}

/// Computes a hash of the icon image.
fn image_to_hash(icon_image: &image::RgbaImage) -> String {
    let mut hasher = DefaultHasher::new();
    icon_image.as_raw().hash(&mut hasher);
    format!("{:x}", hasher.finish())
}

/// Checks if every visible pixel has the same color, so the shape only lives in the
/// alpha channel (theme dependent glyphs drawn for the taskbar) and it can be used as mask.
fn is_glyph_image(icon_image: &image::RgbaImage) -> bool {
    let mut visible = icon_image
        .pixels()
        .filter(|p| p[3] > 0)
        .map(|p| [p[0], p[1], p[2]]);
    let Some(base) = visible.next() else {
        return false;
    };
    visible.all(|rgb| rgb == base)
}

/// Checks if the icon would change from the given patch.
fn has_change(icon: &SysTrayIcon, data: &TrayIconPatch) -> bool {
    data.uid.is_some_and(|uid| icon.uid != Some(uid))
        || data
            .window_handle
            .is_some_and(|handle| icon.window_handle.map(|w| w.handle) != Some(handle))
        || data.guid.is_some_and(|guid| icon.guid != Some(guid))
        || data.tooltip.as_ref().is_some_and(|t| &icon.tooltip != t)
        || data
            .icon_handle
            .is_some_and(|handle| icon.icon_handle != Some(handle))
        || data
            .callback_message
            .is_some_and(|msg| icon.callback_message != Some(msg))
        || data.version.is_some_and(|ver| icon.version != Some(ver))
        || data
            .is_visible
            .is_some_and(|visible| icon.is_visible != visible)
}

/// Key identifying an icon during the session, as the shell does: its guid, or
/// its (window handle + uid).
fn session_identity(data: &IconEventData) -> Option<String> {
    match (data.guid, data.window_handle, data.uid) {
        (Some(guid), _, _) => Some(guid.to_string()),
        (None, Some(handle), Some(uid)) => Some(format!("{handle:x}_{uid}")),
        _ => None,
    }
}

fn default_version_cache_path() -> PathBuf {
    SEELEN_COMMON.app_cache_dir().join(ICON_VERSIONS_FILE)
}

fn version_cache_key(
    executable_path: &Path,
    uid: Option<u32>,
    guid: Option<uuid::Uuid>,
) -> Option<String> {
    if let Some(guid) = guid {
        return Some(guid.to_string());
    }
    let exe = executable_path.to_string_lossy();
    let trimmed = exe.trim();
    if trimmed.is_empty() {
        return None;
    }
    TrayIconConfig::key_for(Path::new(trimmed), uid, None)
}

fn filter_icon_versions(versions: HashMap<String, u32>) -> HashMap<String, u32> {
    versions
        .into_iter()
        .filter(|(k, v)| !k.trim().is_empty() && matches!(v, 3 | 4))
        .collect()
}

fn load_icon_versions(path: &Path) -> HashMap<String, u32> {
    let Ok(content) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<HashMap<String, u32>>(&content) else {
        return HashMap::new();
    };
    filter_icon_versions(parsed)
}

fn save_icon_versions(path: &Path, snapshot: &HashMap<String, u32>) {
    let Ok(bytes) = serde_json::to_vec(snapshot) else {
        return;
    };
    atomic_write_file(path, &bytes).log_error();
}

#[cfg(test)]
mod tests {
    use std::sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering},
    };

    use super::*;
    use crate::utils::lock_free::SyncHashMap;

    static TEMP_DIR_COUNTER: AtomicU32 = AtomicU32::new(0);

    fn temp_cache_dir() -> PathBuf {
        let n = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("slu_tray_ver_{}_{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn test_tray_state(cache_path: PathBuf) -> TrayState {
        let path_cell = OnceLock::new();
        let _ = path_cell.set(cache_path);
        let state = TrayState {
            icons: SyncHashMap::new(),
            owners: SyncHashMap::new(),
            images: SyncHashMap::new(),
            icon_versions: SyncHashMap::new(),
            version_cache_path: path_cell,
            on_event: OnceLock::new(),
        };
        state.init_version_cache();
        state
    }

    fn guid_icon_data(guid: uuid::Uuid, uid: Option<u32>, version: Option<u32>) -> IconEventData {
        IconEventData {
            uid,
            window_handle: None,
            guid: Some(guid),
            tooltip: Some("App".to_string()),
            icon_handle: None,
            callback_message: Some(0x8000),
            version,
            is_visible: Some(true),
            shared_icon: None,
        }
    }

    fn guid_patch(guid: uuid::Uuid, uid: Option<u32>, version: Option<u32>) -> TrayIconPatch {
        TrayIconPatch {
            uid,
            guid: Some(guid),
            tooltip: Some("Updated".to_string()),
            version,
            ..Default::default()
        }
    }

    #[test]
    fn version_cache_key_prefers_guid_and_falls_back_to_exe_and_uid() {
        let guid_a = uuid::Uuid::from_u128(1);
        let guid_b = uuid::Uuid::from_u128(2);

        // Distinct GUID icons from the same executable and uid get distinct keys.
        assert_eq!(
            version_cache_key(Path::new(r"C:\App\App.exe"), Some(0), Some(guid_a)),
            Some(guid_a.to_string())
        );
        assert_ne!(
            version_cache_key(Path::new(r"C:\App\App.exe"), Some(0), Some(guid_a)),
            version_cache_key(Path::new(r"C:\App\App.exe"), Some(0), Some(guid_b))
        );
        // GUID key works even when executable path is empty.
        assert_eq!(
            version_cache_key(Path::new(""), None, Some(guid_a)),
            Some(guid_a.to_string())
        );

        // Fallback without GUID requires non-empty executable path and uid.
        assert_eq!(version_cache_key(Path::new(""), Some(0), None), None);
        assert_eq!(version_cache_key(Path::new("   "), Some(0), None), None);
        assert_eq!(
            version_cache_key(Path::new(r"C:\App\App.exe"), None, None),
            None
        );
        assert_eq!(
            version_cache_key(
                Path::new(r"C:\Program Files\Tencent\Weixin\Weixin.exe"),
                Some(0),
                None
            ),
            Some(r"c:\program files\tencent\weixin\weixin.exe::0".to_string())
        );
        assert_eq!(
            version_cache_key(Path::new(r"C:\Program Files\App\App.exe"), Some(3), None),
            Some(r"c:\program files\app\app.exe::3".to_string())
        );
    }

    #[test]
    fn filter_icon_versions_keeps_only_valid_protocol_versions() {
        let filtered = filter_icon_versions(HashMap::from([
            ("a.exe::0".to_string(), 4),
            ("b.exe::1".to_string(), 3),
            ("c.exe::0".to_string(), 0),
            ("d.exe::0".to_string(), 9),
            ("".to_string(), 4),
        ]));
        assert_eq!(
            filtered,
            HashMap::from([("a.exe::0".to_string(), 4), ("b.exe::1".to_string(), 3)])
        );
    }

    #[test]
    fn icon_versions_round_trip_through_disk() {
        let dir = temp_cache_dir();
        let path = dir.join(ICON_VERSIONS_FILE);
        let original = HashMap::from([
            (
                r"c:\program files\tencent\weixin\weixin.exe::0".to_string(),
                4,
            ),
            (
                r"c:\program files (x86)\nacc\nacccontrol.exe::0".to_string(),
                3,
            ),
        ]);

        save_icon_versions(&path, &original);
        assert_eq!(load_icon_versions(&path), original);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_version_restores_on_rediscovery_but_not_fresh_add() {
        let dir = temp_cache_dir();
        let cache_path = dir.join(ICON_VERSIONS_FILE);
        let guid_v4 = uuid::Uuid::from_u128(0x10);
        let guid_v3 = uuid::Uuid::from_u128(0x20);

        // First Seelen session: two GUID icons sharing uid 0 negotiate different versions.
        let first_session = test_tray_state(cache_path.clone());
        let added_v4 = first_session.process_event(Win32TrayEvent::IconAdd {
            data: guid_icon_data(guid_v4, Some(0), None),
        });
        assert!(matches!(added_v4, Some(SystrayEvent::IconAdd(icon)) if icon.version.is_none()));
        let set_v4 = first_session.process_event(Win32TrayEvent::IconUpdate {
            patch: TrayIconPatch {
                guid: Some(guid_v4),
                version: Some(4),
                ..Default::default()
            },
        });
        assert!(matches!(set_v4, Some(SystrayEvent::IconUpdate(icon)) if icon.version == Some(4)));

        let _ = first_session.process_event(Win32TrayEvent::IconAdd {
            data: guid_icon_data(guid_v3, Some(0), None),
        });
        let set_v3 = first_session.process_event(Win32TrayEvent::IconUpdate {
            patch: TrayIconPatch {
                guid: Some(guid_v3),
                version: Some(3),
                ..Default::default()
            },
        });
        assert!(matches!(set_v3, Some(SystrayEvent::IconUpdate(icon)) if icon.version == Some(3)));

        // Second Seelen session after restart:
        // 1) Rediscovered via `NIM_MODIFY` restores each GUID's cached version independently.
        let second_session = test_tray_state(cache_path.clone());
        let rediscovered_v4 = second_session.process_event(Win32TrayEvent::IconUpdate {
            patch: guid_patch(guid_v4, Some(0), None),
        });
        assert!(
            matches!(rediscovered_v4, Some(SystrayEvent::IconAdd(icon)) if icon.version == Some(4))
        );
        let rediscovered_v3 = second_session.process_event(Win32TrayEvent::IconUpdate {
            patch: guid_patch(guid_v3, Some(0), None),
        });
        assert!(
            matches!(rediscovered_v3, Some(SystrayEvent::IconAdd(icon)) if icon.version == Some(3))
        );

        // 2) Fresh `NIM_ADD` starts on legacy protocol (`None`) even when a cached version exists,
        //    and a subsequent `NIM_MODIFY` without `NIM_SETVERSION` must not inherit the cache.
        let third_session = test_tray_state(cache_path);
        let fresh_add = third_session.process_event(Win32TrayEvent::IconAdd {
            data: guid_icon_data(guid_v4, Some(0), None),
        });
        assert!(matches!(fresh_add, Some(SystrayEvent::IconAdd(icon)) if icon.version.is_none()));
        let modify_after_add = third_session.process_event(Win32TrayEvent::IconUpdate {
            patch: guid_patch(guid_v4, Some(0), None),
        });
        assert!(
            matches!(modify_after_add, Some(SystrayEvent::IconUpdate(icon)) if icon.version.is_none())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
