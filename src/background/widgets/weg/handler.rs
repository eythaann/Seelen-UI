use std::{collections::HashSet, path::PathBuf, sync::LazyLock};

use seelen_core::{handlers::SeelenEvent, state::WegItemData, system_state::WindowIdentity};

use crate::{
    app::emit_to_webviews,
    error::{Result, ResultLogExt},
    platform::{
        shell,
        window::{Window, WindowState},
    },
    state::WEG_ITEMS_MANAGER,
    system_modules::start::StartMenuManager,
    utils::lock_free::TracedMutex,
    widgets::{
        permissions::{WidgetPerm, request_widget_permission},
        webview::native_window,
    },
};

impl crate::tauri_handlers::Handlers {
    pub fn weg_close_app(webview: tauri::WebviewWindow, id: WindowIdentity) -> Result<()> {
        request_widget_permission(&webview, WidgetPerm::ManageAppWindows)?;
        Window::try_from(&id)?.close()
    }

    pub fn weg_kill_app(webview: tauri::WebviewWindow, id: WindowIdentity) -> Result<()> {
        request_widget_permission(&webview, WidgetPerm::KillProcesses)?;
        // validated so a reused handle can't make it kill another process
        Window::try_from(&id)?.process().kill()
    }

    pub fn weg_toggle_window_state(
        webview: tauri::WebviewWindow,
        id: WindowIdentity,
        was_focused: bool,
    ) -> Result<()> {
        request_widget_permission(&webview, WidgetPerm::ManageAppWindows)?;
        let window = Window::try_from(&id)?;
        // was_focused is intented to know if the window was focused before click on the dock item
        // on click the items makes the dock being focused.
        if was_focused {
            window.set_state_async(WindowState::Minimized)?;
        } else {
            window.unminimize()?;
            window.focus()?;
        }
        Ok(())
    }

    /// Peeks a window like the native taskbar does from its thumbnails; `None` ends the peek.
    pub fn weg_peek_window(
        webview: tauri::WebviewWindow,
        id: Option<WindowIdentity>,
    ) -> Result<()> {
        request_widget_permission(&webview, WidgetPerm::ManageAppWindows)?;
        let Some(id) = id else {
            return super::imp::end_peek();
        };
        let target = Window::try_from(&id)?;
        let popup = native_window(&webview)?;
        end_peek_when_destroyed(&webview);
        super::imp::peek_window(popup.handle(), target.handle())
    }

    pub fn weg_pin_item(
        webview: tauri::WebviewWindow,
        path: PathBuf,
        umid: Option<String>,
    ) -> Result<()> {
        request_widget_permission(&webview, WidgetPerm::ModifyConfiguration)?;

        // packaged apps have no path, only the umid
        let (umid, display_name) = if path.as_os_str().is_empty() {
            let umid = umid.ok_or("Invalid path")?;
            let display_name = StartMenuManager::instance()
                .get_by_file_umid(&umid)
                .map(|item| item.display_name.clone())
                .unwrap_or_else(|| umid.clone());
            (Some(umid), display_name)
        } else {
            if !path.exists() || path.is_dir() {
                return Err("Invalid path".into());
            }
            let umid = umid.or_else(|| shell::file_app_id(&path).ok());
            let display_name = shell::file_display_name(&path).unwrap_or_else(|_| {
                path.file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_else(|| "Unknown".to_string())
            });
            (umid, display_name)
        };

        let item = WegItemData {
            id: uuid::Uuid::new_v4(),
            display_name,
            umid,
            path,
            pinned: true,
            prevent_pinning: false,
            relaunch: None,
        };

        emit_to_webviews(SeelenEvent::WegAddItem, &item);
        Ok(())
    }

    pub fn weg_import_pinned_taskbar_items(webview: tauri::WebviewWindow) -> Result<usize> {
        request_widget_permission(&webview, WidgetPerm::ModifyConfiguration)?;
        let count = WEG_ITEMS_MANAGER.import_from_windows_taskbar()?;

        // Emit event to notify all webviews about the updated items
        if count > 0 {
            let items = WEG_ITEMS_MANAGER.get();
            emit_to_webviews(SeelenEvent::WegItemsChanged, items);
        }

        Ok(count)
    }
}

/// A peek must never outlive the popup that started it (e.g. a lazy popup unloaded mid-peek).
fn end_peek_when_destroyed(webview: &tauri::WebviewWindow) {
    static WATCHED: LazyLock<TracedMutex<HashSet<String>>> =
        LazyLock::new(|| TracedMutex::new(HashSet::new()));
    let label = webview.label().to_string();
    if !WATCHED.lock().insert(label.clone()) {
        return;
    }
    webview.on_window_event(move |event| {
        if let tauri::WindowEvent::Destroyed = event {
            WATCHED.lock().remove(&label);
            super::imp::end_peek().log_error();
        }
    });
}
