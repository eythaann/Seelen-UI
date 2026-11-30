pub mod cli;
mod creation_queue;
pub mod loader;
pub mod manager;
pub mod permissions;
pub mod popups;
pub mod task_switcher;
pub mod toolbar;
mod trigger_queue;
pub mod wallpaper_manager;
pub mod webview;
pub mod weg;
pub mod window_manager;

use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};

use seelen_core::{
    Rect,
    handlers::SeelenEvent,
    resource::ResourceId,
    state::{
        Alignment, WidgetDebugInfo, WidgetInstanceMode, WidgetStatus, WidgetTriggerPayload,
        context_menu::ContextMenu, dialog::Dialog,
    },
    system_state::{AppBarEdge, WindowHandle, WindowIdentity, ZOrder},
};
use tauri::{Emitter, Manager};

use crate::{
    app::{emit_to_webviews, get_app_handle},
    error::Result,
    platform::{cursor, shell},
    resources::RESOURCES,
    state::FULL_STATE,
    utils::{atomic_write_file, constants::SEELEN_COMMON, lock_free::SyncHashMap},
    widgets::{manager::WIDGET_MANAGER, trigger_queue::TriggerQueue, webview::WidgetWebviewLabel},
};

static PENDING_TRIGGERS: LazyLock<
    SyncHashMap<WidgetWebviewLabel, TriggerQueue<WidgetTriggerPayload>>,
> = LazyLock::new(SyncHashMap::new);

fn trigger_widget_inner(
    mut payload: WidgetTriggerPayload,
    owner_hwnd: Option<WindowHandle>,
) -> Result<()> {
    let state = FULL_STATE.load();
    if !state.is_widget_enabled(&payload.id) {
        return Err("Can't trigger a disabled widget".into());
    }

    let widget = RESOURCES
        .widgets
        .read_sync(&payload.id, |_, w| w.clone())
        .ok_or("Widget not found")?;

    let monitor_id = payload.monitor_id.as_ref().map(|id| id.to_string());
    let label = WidgetWebviewLabel::new(
        &payload.id,
        monitor_id.as_deref(),
        payload.instance_id.as_ref(),
    );

    match widget.instances {
        WidgetInstanceMode::Single => {}
        WidgetInstanceMode::ReplicaByMonitor => {
            if payload.monitor_id.is_none() {
                return Err("Monitor id is required for replica by monitor widgets".into());
            }
        }
        WidgetInstanceMode::Multiple => {
            let Some(instance_id) = &payload.instance_id else {
                return Err("Instance id is required for multiple instance widgets".into());
            };

            WIDGET_MANAGER.deployments.get(&payload.id, |container| {
                if !container.pods.contains_key(&label) {
                    container.create_runtime_instance(instance_id, owner_hwnd);
                }
            });
        }
    }

    match &mut payload.desired_position {
        None => payload.desired_position = Some(cursor::position()?),
        // `i32::MIN` marks an axis as unset, so it falls back to the cursor position on
        // that axis while keeping the caller-provided value on the other.
        Some(pos) if pos.x == i32::MIN || pos.y == i32::MIN => {
            let cursor = cursor::position()?;
            if pos.x == i32::MIN {
                pos.x = cursor.x;
            }
            if pos.y == i32::MIN {
                pos.y = cursor.y;
            }
        }
        Some(_) => {}
    }

    if !dispatch_trigger(&label, Some(payload))? {
        log::trace!("Trigger postponed, because widget instance is not ready: {label}");
        WIDGET_MANAGER.deployments.get(&label.widget_id, |c| {
            c.start_webview(&label);
        });
    }
    Ok(())
}

fn dispatch_trigger(
    label: &WidgetWebviewLabel,
    incoming: Option<WidgetTriggerPayload>,
) -> Result<bool> {
    let (ready, mut next) = PENDING_TRIGGERS.with_lock(|queues| {
        let ready = WIDGET_MANAGER.is_ready(label);
        let queue = queues
            .entry(label.clone())
            .or_insert_with(TriggerQueue::new);
        let first = queue.submit(ready, incoming);
        if queue.is_idle() {
            queues.remove(label);
        }
        (ready, first)
    });
    // Only the caller holding the next payload drains this label. Emit outside
    // both registry and queue locks, including when a second caller adds work.
    let mut result = Ok(());
    while let Some(payload) = next {
        let sent =
            get_app_handle().emit_to(label.raw.clone(), SeelenEvent::WidgetTriggered, &payload);
        result = result.and(sent);
        next = PENDING_TRIGGERS.with_lock(|queues| {
            let queue = queues.get_mut(label)?;
            let next = queue.next();
            if queue.is_idle() {
                queues.remove(label);
            }
            next
        });
    }
    result?;
    Ok(ready)
}

/// Trigger a dialog from backend code (no owner webview; button events are emitted globally).
pub fn trigger_dialog_backend(dialog: Dialog) -> Result<()> {
    let mut payload = WidgetTriggerPayload::new("@seelen/dialog".into());
    payload.instance_id = Some(dialog.identifier);
    payload.align_x = Some(Alignment::Center);
    payload.align_y = Some(Alignment::Center);

    payload.add_custom_arg("dialog", serde_json::to_value(&dialog)?);

    trigger_widget_inner(payload, None)
}

pub fn show_settings() -> Result<()> {
    crate::tauri_handlers::Handlers::trigger_widget(WidgetTriggerPayload::new(
        "@seelen/settings".into(),
    ))
}

pub fn show_settings_at(route: &str) -> Result<()> {
    let mut payload = WidgetTriggerPayload::new("@seelen/settings".into());
    payload.add_custom_arg("route", route);
    crate::tauri_handlers::Handlers::trigger_widget(payload)
}

fn widget_data_dir(webview: &tauri::WebviewWindow) -> Result<PathBuf> {
    let label = WidgetWebviewLabel::try_from_raw(webview.label())?;
    let data_dir = SEELEN_COMMON.app_data_dir().join("data");

    let folder = match &*label.widget_id {
        ResourceId::Local(id) => id.trim_start_matches("@").replace("/", "-"),
        ResourceId::Remote(uuid) => uuid.to_string(),
    };

    let path = data_dir.join(folder);
    std::fs::create_dir_all(&path)?;
    Ok(path)
}

pub fn notify_widget_statuses_change() {
    std::thread::spawn(|| {
        let mut result = Vec::new();
        WIDGET_MANAGER.deployments.for_each(|(_, deployment)| {
            deployment.pods.for_each(|(_, pod)| {
                result.push(WidgetDebugInfo {
                    label: pod.label.raw.clone(),
                    widget_id: pod.label.widget_id.to_string(),
                    monitor_id: pod.label.monitor_id.as_ref().map(|m| m.to_string()),
                    instance_id: pod.label.instance_id.map(|id| id.to_string()),
                    status: *pod.status(),
                    webview_window_id: pod
                        .hwnd()
                        .map(|h| crate::platform::window::Window::from(h).id()),
                });
            });
        });
        emit_to_webviews(SeelenEvent::WidgetDebugInfoChanged, result);
    });
}

fn resolve_safe_path(base: &Path, filename: &str) -> Result<PathBuf> {
    let filename_path = PathBuf::from(filename);

    if filename_path.is_absolute() {
        return Err("Absolute paths are not allowed".into());
    }

    let joined = base.join(filename_path);
    let base_canon = base.canonicalize()?;

    let target_canon = joined.canonicalize().or_else(|_| {
        // if file does not exist, canonicalize the parent
        let parent = joined.parent().ok_or("Invalid path")?;
        let parent_canon = parent.canonicalize()?;
        Result::Ok(parent_canon.join(joined.file_name().ok_or("Invalid filename")?))
    })?;

    if !target_canon.starts_with(&base_canon) {
        return Err("Path traversal attempt detected >:(".into());
    }

    Ok(target_canon)
}

impl crate::tauri_handlers::Handlers {
    pub fn set_current_widget_status(
        webview: tauri::WebviewWindow,
        status: WidgetStatus,
    ) -> Result<()> {
        let label = WidgetWebviewLabel::try_from_raw(webview.label())?;
        let hwnd = webview::native_window(&webview)?.handle();
        if WIDGET_MANAGER.set_status(&label, hwnd, status) {
            dispatch_trigger(&label, None)?;
        }
        Ok(())
    }

    pub fn trigger_widget(payload: WidgetTriggerPayload) -> Result<()> {
        trigger_widget_inner(payload, None)
    }

    pub fn trigger_context_menu(
        webview: tauri::WebviewWindow,
        menu: ContextMenu,
        forward_to: Option<String>,
    ) -> Result<()> {
        let owner = WidgetWebviewLabel::try_from_raw(webview.label())?;
        let owner_hwnd = webview::native_window(&webview)?.handle();

        let mut payload = WidgetTriggerPayload::new("@seelen/context-menu".into());
        payload.instance_id = Some(menu.identifier);
        payload.align_x = menu.align_x;
        payload.align_y = menu.align_y;

        payload.add_custom_arg("menu", serde_json::to_value(menu)?);
        payload.add_custom_arg("owner", serde_json::to_value(&owner.raw)?);
        payload.add_custom_arg(
            "forwardTo",
            serde_json::to_value(forward_to.unwrap_or(owner.raw))?,
        );
        trigger_widget_inner(payload, Some(owner_hwnd))
    }

    /// Trigger a dialog from within a widget (the owner webview is used for event routing).
    pub fn trigger_dialog(webview: tauri::WebviewWindow, dialog: Dialog) -> Result<()> {
        let owner = WidgetWebviewLabel::try_from_raw(webview.label())?;
        let owner_hwnd = webview::native_window(&webview)?.handle();

        let mut payload = WidgetTriggerPayload::new("@seelen/dialog".into());
        payload.instance_id = Some(dialog.identifier);

        payload.add_custom_arg("dialog", serde_json::to_value(&dialog)?);
        payload.add_custom_arg("owner", serde_json::to_value(&owner.raw)?);

        trigger_widget_inner(payload, Some(owner_hwnd))
    }

    pub fn get_self_window_handle(webview: tauri::WebviewWindow) -> Result<WindowIdentity> {
        Ok(webview::native_window(&webview)?.id())
    }

    pub fn normalize_self_device_pixel_ratio(webview: tauri::WebviewWindow) -> Result<()> {
        webview::lock_rasterization_scale_to_one(&webview)
    }

    pub fn set_self_position(webview: tauri::WebviewWindow, rect: Rect) -> Result<()> {
        webview::set_position(&webview, &rect)
    }

    pub fn set_self_z_order(webview: tauri::WebviewWindow, z_order: ZOrder) -> Result<()> {
        webview::native_window(&webview)?.set_z_order(z_order)
    }

    pub fn request_focus(webview: tauri::WebviewWindow) -> Result<()> {
        let window = webview::native_window(&webview)?;
        if !window.is_window() {
            return Ok(());
        }
        window.focus()?;
        Ok(())
    }

    pub fn show_start_menu() -> Result<()> {
        let guard = FULL_STATE.load();
        if guard.is_widget_enabled(&"@seelen/apps-menu".into()) {
            Self::trigger_widget(WidgetTriggerPayload::new("@seelen/apps-menu".into()))?;
            return Ok(());
        }
        shell::open_native_start_menu()
    }

    pub fn write_data_file(
        webview: tauri::WebviewWindow,
        filename: String,
        content: String,
    ) -> Result<()> {
        let base_path = widget_data_dir(&webview)?;
        let path = resolve_safe_path(&base_path, &filename)?;
        atomic_write_file(&path, content.as_bytes())?;
        Ok(())
    }

    pub fn read_data_file(webview: tauri::WebviewWindow, filename: String) -> Result<String> {
        let base_path = widget_data_dir(&webview)?;
        let path = resolve_safe_path(&base_path, &filename)?;
        Ok(std::fs::read_to_string(path)?)
    }

    pub fn debug_get_widgets_statuses() -> Vec<WidgetDebugInfo> {
        let mut result = Vec::new();
        WIDGET_MANAGER.deployments.for_each(|(_, deployment)| {
            deployment.pods.for_each(|(_, pod)| {
                result.push(WidgetDebugInfo {
                    label: pod.label.raw.clone(),
                    widget_id: pod.label.widget_id.to_string(),
                    monitor_id: pod.label.monitor_id.as_ref().map(|m| m.to_string()),
                    instance_id: pod.label.instance_id.map(|id| id.to_string()),
                    status: *pod.status(),
                    webview_window_id: pod
                        .hwnd()
                        .map(|h| crate::platform::window::Window::from(h).id()),
                });
            });
        });
        result
    }

    pub fn debug_open_dev_tools(label: String) -> Result<()> {
        let window = get_app_handle()
            .get_webview_window(&label)
            .ok_or("Widget window not found")?;
        window.open_devtools();
        Ok(())
    }

    pub fn register_app_bar(
        webview: tauri::WebviewWindow,
        rect: Rect,
        edge: AppBarEdge,
    ) -> Result<()> {
        let label = WidgetWebviewLabel::try_from_raw(webview.label())?;
        log::info!(target: &label.decoded, "Registering as Shell Bar");

        webview::register_app_bar(&webview, &rect, edge)
    }

    pub fn unregister_app_bar(webview: tauri::WebviewWindow) -> Result<()> {
        let label = WidgetWebviewLabel::try_from_raw(webview.label())?;
        log::info!(target: &label.decoded, "Unregistering as Shell Bar");

        webview::unregister_app_bar(&webview)
    }
}
