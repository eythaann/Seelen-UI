use std::{
    collections::HashSet,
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
        domain::{SystemTrayEvent, TrayIconConfig},
    },
    utils::constants::SEELEN_COMMON,
    windows_api::{WindowsApi, icon::convert_hicon_to_rgba_image},
};
use slu_ipc::messages::{IconEventData, TrayIconPatch, Win32TrayEvent};

/// Superseded icon images kept cached per owner (see `release_unused_images`).
const MAX_UNUSED_IMAGES_PER_OWNER: usize = 8;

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

    /// Remembers the version negotiated by an icon (`NIM_SETVERSION`) and reports it, so it
    /// can be restored when the icon is found again in a later session.
    fn remember_version(&self, key: Option<String>, version: u32) {
        let Some(key) = key else {
            return;
        };
        if self.known_versions.upsert(key.clone(), version) != Some(version) {
            self.emit(SystemTrayEvent::VersionNegotiated { key, version });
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

    /// Drops (and deletes from disk) the cached images that are no longer in use: every image
    /// of an owner that no longer has icons, and the superseded ones of a live owner beyond
    /// [`MAX_UNUSED_IMAGES_PER_OWNER`] (icons recreated with a new `HICON` on every update,
    /// e.g. animated icons, would otherwise grow the cache without bound).
    fn release_unused_images(&self) {
        let mut owners: HashSet<String> = HashSet::new();
        let mut used_paths: HashSet<PathBuf> = HashSet::new();
        self.icons.for_each(|(id, icon)| {
            owners.insert(image_owner_key(icon.window_handle, id));
            if let Some(path) = &icon.icon_path {
                used_paths.insert(path.clone());
            }
        });

        let mut released: Vec<PathBuf> = Vec::new();
        self.images.retain(|(owner, images)| {
            if !owners.contains(owner) {
                // An icon whose window handle changed can still point to an image cached under
                // its previous owner key: release those only once no live icon uses them.
                images.retain(|_, image| {
                    let used = used_paths.contains(&image.path);
                    if !used {
                        released.push(image.path.clone());
                    }
                    used
                });
                return !images.is_empty();
            }
            let mut unused: Vec<isize> = images
                .iter()
                .filter(|(_, image)| !used_paths.contains(&image.path))
                .map(|(handle, _)| *handle)
                .collect();
            if unused.len() > MAX_UNUSED_IMAGES_PER_OWNER {
                unused.sort_unstable();
                let excess = unused.len() - MAX_UNUSED_IMAGES_PER_OWNER;
                for handle in unused.into_iter().take(excess) {
                    if let Some(image) = images.remove(&handle) {
                        released.push(image.path);
                    }
                }
            }
            true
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

    /// (Re)starts the timer that ends the blink of the icon (see `TrayState::stop_blinking`).
    fn delay_blink_end(&self, session_id: &str) {
        if let Some(blink_end) = self.blink_end.get() {
            blink_end.call(session_id.to_string());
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
            return self.update_stored_icon(stored, &TrayIconPatch::from(icon_data.clone()));
        }
        let executable_path = window_program_path(icon_data).unwrap_or_default();
        self.store_new_icon(icon_data, executable_path)
    }

    /// `NIM_MODIFY` / `NIM_SETVERSION`: patches a known icon. An unknown icon was added
    /// before the hook was installed (e.g. shell icons, or apps that ignore `TaskbarCreated`
    /// when Seelen restarts), so it is added as on `NIM_ADD`, with the protocol version it
    /// negotiated last time, as `NIM_MODIFY` doesn't carry it.
    fn process_nim_update(&self, patch: &TrayIconPatch) -> Option<SystrayEvent> {
        let mut icon_data = IconEventData::from(patch.clone());
        if let Some(stored) = self.find_stored_icon(&icon_data) {
            if let Some(version) = patch.version {
                let key = TrayIconConfig::key_for(
                    &stored.executable_path,
                    patch.uid.or(stored.uid),
                    patch.guid.or(stored.guid),
                );
                self.remember_version(key, version);
            }
            return self.update_stored_icon(stored, patch);
        }

        let executable_path = window_program_path(&icon_data).unwrap_or_default();
        let key = TrayIconConfig::key_for(&executable_path, icon_data.uid, icon_data.guid);
        match icon_data.version {
            Some(version) => self.remember_version(key, version),
            None => icon_data.version = key.and_then(|key| self.known_versions.get(&key, |v| *v)),
        }
        self.store_new_icon(&icon_data, executable_path)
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
    ) -> Option<SystrayEvent> {
        let mut icon_data = patch.clone();
        // a cleared tooltip falls back to the app name, as on creation
        if icon_data.tooltip.as_ref().is_some_and(|t| t.is_empty()) {
            let window_handle = icon_data
                .window_handle
                .or(icon.window_handle.map(|w| w.handle));
            icon_data.tooltip = Some(app_name(window_handle).unwrap_or_default());
        }
        let icon_data = &icon_data;

        // every real image received while blinking delays the end of the blink
        if icon.is_blinking && icon_data.icon_handle.is_some_and(|handle| handle != 0) {
            self.delay_blink_end(&icon.session_id);
        }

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

        // A null image clears the icon to blink it, the last image is kept to be shown meanwhile.
        if icon_data.icon_handle == Some(0) && !icon.is_blinking {
            log::trace!("Tray icon started blinking: {}", icon.session_id);
            icon.is_blinking = true;
        }

        // Avoid re-reading the icon image if it's the same as the existing icon.
        if let Some(icon_handle) = icon_data.icon_handle
            && icon_handle != 0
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
        self.release_unused_images();
        Some(SystrayEvent::IconUpdate(icon))
    }

    /// Stores an icon seen for the first time.
    fn store_new_icon(
        &self,
        icon_data: &IconEventData,
        executable_path: PathBuf,
    ) -> Option<SystrayEvent> {
        // Skip icons that cannot be identified.
        let session_id = session_identity(icon_data)?;
        log::trace!("Tray icon added: {session_id} ({executable_path:?})");

        let window_handle = icon_data.window_handle.map(|h| Window::from(h).id());
        // found again (`NIM_MODIFY`) while clearing its image to blink
        let is_blinking = icon_data.icon_handle == Some(0);
        let icon_handle = icon_data.icon_handle.filter(|handle| *handle != 0);
        let image = icon_handle.and_then(|handle| {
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
            icon_handle,
            icon_image_hash: image.as_ref().map(|image| image.hash.clone()),
            icon_path: image.as_ref().map(|image| image.path.clone()),
            is_glyph: image.is_some_and(|image| image.is_glyph),
            callback_message: icon_data.callback_message,
            version: icon_data.version,
            // an icon added without state is visible
            is_visible: icon_data.is_visible.unwrap_or(true),
            is_promoted: false,
            is_blinking,
        };

        if let Some(window_handle) = icon.window_handle {
            self.track_owner(&icon.session_id, window_handle.handle);
        }
        self.icons.upsert(icon.session_id.clone(), icon.clone());
        self.release_unused_images();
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

/// Deletes the tray icon images left in the temp dir by a previous run.
///
/// Owner keys include the process identity, so images of a previous run are never reused;
/// called once at startup, before any icon is processed.
pub(super) fn remove_stale_icon_images(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file() && is_icon_image_file(&entry.file_name().to_string_lossy()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Whether the file name has the shape of an icon image written by `save_icon_image`,
/// `{owner_key}__{icon_handle:x}.png`, so other files in the temp dir (badges, DLLs,
/// window manager storage or directories) are not touched.
fn is_icon_image_file(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".png") else {
        return false;
    };
    let Some((owner, handle)) = stem.rsplit_once("__") else {
        return false;
    };
    !owner.is_empty() && !handle.is_empty() && handle.bytes().all(|b| b.is_ascii_hexdigit())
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
        || data.icon_handle.is_some_and(|handle| match handle {
            0 => !icon.is_blinking,
            handle => icon.icon_handle != Some(handle),
        })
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, OnceLock};

    use super::*;
    use crate::utils::{
        keyed_debounce::KeyedDebounce,
        lock_free::{SyncHashMap, TracedMutex},
    };

    type Reported = Arc<TracedMutex<Vec<(String, u32)>>>;

    /// State as left by a previous session that saw the given versions, collecting the
    /// versions reported from now on.
    fn tray_state(known_versions: &[(uuid::Uuid, u32)]) -> (TrayState, Reported) {
        let reported: Reported = Arc::new(TracedMutex::new(Vec::new()));
        let state = TrayState {
            icons: SyncHashMap::new(),
            owners: SyncHashMap::new(),
            images: SyncHashMap::new(),
            known_versions: SyncHashMap::new(),
            on_event: OnceLock::new(),
            blink_end: OnceLock::new(),
        };
        state.known_versions.replace(
            known_versions
                .iter()
                .map(|(guid, version)| (guid.to_string(), *version))
                .collect(),
        );
        let sink = reported.clone();
        let _ = state.on_event.set(Box::new(move |event| {
            if let SystemTrayEvent::VersionNegotiated { key, version } = event {
                sink.lock().push((key, version));
            }
        }));
        (state, reported)
    }

    fn add(guid: uuid::Uuid) -> Win32TrayEvent {
        Win32TrayEvent::IconAdd {
            data: IconEventData {
                uid: Some(0),
                window_handle: None,
                guid: Some(guid),
                tooltip: Some("App".to_string()),
                icon_handle: None,
                callback_message: Some(0x8000),
                version: None,
                is_visible: Some(true),
                shared_icon: None,
            },
        }
    }

    fn modify(guid: uuid::Uuid) -> Win32TrayEvent {
        Win32TrayEvent::IconUpdate {
            patch: TrayIconPatch {
                uid: Some(0),
                guid: Some(guid),
                tooltip: Some("Updated".to_string()),
                ..Default::default()
            },
        }
    }

    fn set_version(guid: uuid::Uuid, version: u32) -> Win32TrayEvent {
        Win32TrayEvent::IconUpdate {
            patch: TrayIconPatch {
                guid: Some(guid),
                version: Some(version),
                ..Default::default()
            },
        }
    }

    fn version_of(event: Option<SystrayEvent>) -> Option<u32> {
        match event {
            Some(SystrayEvent::IconAdd(icon) | SystrayEvent::IconUpdate(icon)) => icon.version,
            _ => None,
        }
    }

    #[test]
    fn reports_negotiated_versions_once() {
        let guid = uuid::Uuid::from_u128(1);
        let (state, reported) = tray_state(&[]);

        assert_eq!(version_of(state.process_event(add(guid))), None);
        assert_eq!(
            version_of(state.process_event(set_version(guid, 4))),
            Some(4)
        );
        state.process_event(set_version(guid, 4));

        assert_eq!(*reported.lock(), [(guid.to_string(), 4)]);
    }

    #[test]
    fn restores_known_version_only_on_icons_found_again() {
        let found_again = uuid::Uuid::from_u128(1);
        let re_added = uuid::Uuid::from_u128(2);
        let (state, reported) = tray_state(&[(found_again, 4), (re_added, 3)]);

        // added before Seelen started, only seen on its next `NIM_MODIFY`
        let event = state.process_event(modify(found_again));
        assert!(matches!(event, Some(SystrayEvent::IconAdd(_))));
        assert_eq!(version_of(event), Some(4));

        // a fresh `NIM_ADD` starts on the legacy protocol until its own `NIM_SETVERSION`
        assert_eq!(version_of(state.process_event(add(re_added))), None);
        state.process_event(modify(re_added));
        assert_eq!(
            state.icons.get(&re_added.to_string(), |icon| icon.version),
            Some(None)
        );

        assert!(reported.lock().is_empty());
    }

    fn set_icon(guid: uuid::Uuid, icon_handle: isize) -> Win32TrayEvent {
        Win32TrayEvent::IconUpdate {
            patch: TrayIconPatch {
                guid: Some(guid),
                icon_handle: Some(icon_handle),
                ..Default::default()
            },
        }
    }

    fn is_blinking(state: &TrayState, guid: uuid::Uuid) -> Option<bool> {
        state.icons.get(&guid.to_string(), |icon| icon.is_blinking)
    }

    #[test]
    fn null_image_starts_blinking_once_keeping_the_image() {
        let guid = uuid::Uuid::from_u128(1);
        let (state, _) = tray_state(&[]);
        state.process_event(add(guid));
        state.icons.with_lock(|icons| {
            let icon = icons.get_mut(&guid.to_string()).unwrap();
            icon.icon_handle = Some(0x1234);
            icon.icon_path = Some(PathBuf::from("icon.png"));
        });

        assert!(state.process_event(set_icon(guid, 0)).is_some());
        assert_eq!(is_blinking(&state, guid), Some(true));
        assert_eq!(
            state.icons.get(&guid.to_string(), |icon| (
                icon.icon_handle,
                icon.icon_path.clone()
            )),
            Some((Some(0x1234), Some(PathBuf::from("icon.png"))))
        );

        // the same image as before and further clears don't change anything while blinking
        assert!(state.process_event(set_icon(guid, 0x1234)).is_none());
        assert!(state.process_event(set_icon(guid, 0)).is_none());
        assert_eq!(is_blinking(&state, guid), Some(true));
    }

    #[test]
    fn icon_found_again_while_blinking_has_no_image() {
        let guid = uuid::Uuid::from_u128(1);
        let (state, _) = tray_state(&[]);

        let Some(SystrayEvent::IconAdd(icon)) = state.process_event(set_icon(guid, 0)) else {
            panic!("icon should be added");
        };
        assert!(icon.is_blinking);
        assert_eq!(icon.icon_handle, None);
    }

    #[test]
    fn real_images_delay_the_end_of_the_blink() {
        let guid = uuid::Uuid::from_u128(1);
        let (state, _) = tray_state(&[]);
        let delayed: Arc<TracedMutex<Vec<String>>> = Arc::new(TracedMutex::new(Vec::new()));
        let sink = delayed.clone();
        let _ = state.blink_end.set(KeyedDebounce::new(
            std::time::Duration::ZERO,
            move |session_id| sink.lock().push(session_id),
        ));

        state.process_event(add(guid));
        state.icons.with_lock(|icons| {
            icons.get_mut(&guid.to_string()).unwrap().icon_handle = Some(0x1234);
        });

        // an image received while not blinking doesn't delay anything
        state.process_event(set_icon(guid, 0x1234));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert!(delayed.lock().is_empty());

        state.process_event(set_icon(guid, 0));
        state.process_event(set_icon(guid, 0x1234));
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(*delayed.lock(), [guid.to_string()]);

        state.stop_blinking(&guid.to_string());
        assert_eq!(is_blinking(&state, guid), Some(false));
    }

    #[test]
    fn icon_found_again_by_set_version_reports_it() {
        let guid = uuid::Uuid::from_u128(1);
        let (state, reported) = tray_state(&[(guid, 3)]);

        assert_eq!(
            version_of(state.process_event(set_version(guid, 4))),
            Some(4)
        );
        assert_eq!(*reported.lock(), [(guid.to_string(), 4)]);
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "slu-tray-icon-images-test-{}",
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn cached_image(dir: &Path, name: &str) -> SavedIconImage {
        let path = dir.join(name);
        std::fs::write(&path, b"png").unwrap();
        SavedIconImage {
            hash: name.to_string(),
            path,
            is_glyph: false,
        }
    }

    #[test]
    fn previous_run_images_are_removed_keeping_other_temp_files() {
        let dir = TestDir::new();
        let image = cached_image(&dir.0, "1204e6_2d1c_1dd909ed5b61ad__1a2b3c.png");
        let guid_image = cached_image(&dir.0, "0f8fad5b-d9cb-469f-a165-70867728950e__1f.png");
        let badge = cached_image(&dir.0, "1204e6_badge.png");
        let not_hex = cached_image(&dir.0, "owner__glyph.png");
        let dll = dir.0.join("sluhk-abc123.dll");
        std::fs::write(&dll, b"dll").unwrap();
        let wm = dir.0.join("twm_1a2b.json");
        std::fs::write(&wm, b"{}").unwrap();
        let sub = dir.0.join("taskbar-guard").join("sluhk-abc123.dll");
        std::fs::create_dir_all(sub.parent().unwrap()).unwrap();
        std::fs::write(&sub, b"dll").unwrap();

        remove_stale_icon_images(&dir.0);

        assert!(!image.path.exists());
        assert!(!guid_image.path.exists());
        for kept in [&badge.path, &not_hex.path, &dll, &wm, &sub] {
            assert!(kept.exists(), "{kept:?} should be kept");
        }
    }

    #[test]
    fn superseded_images_of_live_owners_are_capped() {
        let dir = TestDir::new();
        let guid = uuid::Uuid::from_u128(1);
        let (state, _) = tray_state(&[]);
        state.process_event(add(guid));

        let used = cached_image(&dir.0, "used.png");
        let used_path = used.path.clone();
        state.icons.with_lock(|icons| {
            let icon = icons.get_mut(&guid.to_string()).unwrap();
            icon.icon_handle = Some(100);
            icon.icon_path = Some(used_path.clone());
        });

        let mut paths = vec![used_path.clone()];
        let mut cache = std::collections::HashMap::new();
        cache.insert(100isize, used);
        for handle in 1..=(MAX_UNUSED_IMAGES_PER_OWNER as isize + 2) {
            let image = cached_image(&dir.0, &format!("{handle}.png"));
            paths.push(image.path.clone());
            cache.insert(handle, image);
        }
        state.images.with_lock(|images| {
            images.insert(guid.to_string(), cache);
        });

        state.release_unused_images();

        let cached = state
            .images
            .get(&guid.to_string(), |images| images.len())
            .unwrap();
        assert_eq!(cached, MAX_UNUSED_IMAGES_PER_OWNER + 1);
        // the image in use by the icon is never released
        assert!(used_path.exists());
        let missing = paths.iter().filter(|path| !path.exists()).count();
        assert_eq!(missing, 2);
        let on_disk = std::fs::read_dir(&dir.0)
            .unwrap()
            .flatten()
            .filter(|entry| entry.path().is_file())
            .count();
        assert_eq!(on_disk, cached);
    }

    #[test]
    fn images_of_owners_without_icons_are_removed() {
        let dir = TestDir::new();
        let (state, _) = tray_state(&[]);
        let image = cached_image(&dir.0, "dead.png");
        let dead_path = image.path.clone();
        state.images.with_lock(|images| {
            images.insert("dead-owner".to_string(), [(1isize, image)].into());
        });

        state.release_unused_images();

        assert!(state.images.is_empty());
        assert!(!dead_path.exists());
    }

    #[test]
    fn images_referenced_by_an_icon_are_kept_after_its_owner_key_changes() {
        let dir = TestDir::new();
        let guid = uuid::Uuid::from_u128(1);
        let (state, _) = tray_state(&[]);
        state.process_event(add(guid));

        // cached under its guid (no window handle), then the icon got a window handle
        let image = cached_image(&dir.0, "guid__1.png");
        let image_path = image.path.clone();
        state.icons.with_lock(|icons| {
            let icon = icons.get_mut(&guid.to_string()).unwrap();
            icon.window_handle = Some(WindowIdentity::from_handle(0x1234));
            icon.icon_handle = Some(1);
            icon.icon_path = Some(image_path.clone());
        });
        state.images.with_lock(|images| {
            images.insert(guid.to_string(), [(1isize, image)].into());
        });

        state.release_unused_images();

        assert!(image_path.exists());
        assert_eq!(
            state
                .images
                .get(&guid.to_string(), |images| images.contains_key(&1)),
            Some(true)
        );
    }
}
