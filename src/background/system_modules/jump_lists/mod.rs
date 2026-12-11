mod application;
mod domain;

use std::{path::PathBuf, sync::Once};

use seelen_core::{
    handlers::SeelenEvent,
    system_state::{AppJumpList, Relaunch},
};

use crate::{
    app::emit_to_webviews,
    error::Result,
    widgets::permissions::{WidgetPerm, request_widget_permission},
};

use self::{application::JumpListsManager, domain::JumpListApp};

fn get_manager() -> &'static JumpListsManager {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        JumpListsManager::subscribe(|_event| {
            emit_to_webviews(SeelenEvent::JumpListsChanged, ());
        });
    });
    JumpListsManager::instance()
}

impl crate::tauri_handlers::Handlers {
    pub fn get_app_jump_list(
        path: Option<PathBuf>,
        umid: Option<String>,
        relaunch: Option<Relaunch>,
    ) -> Result<AppJumpList> {
        get_manager().get_jump_list(JumpListApp {
            path,
            umid,
            relaunch,
        })
    }

    pub fn launch_jump_list_entry(webview: tauri::WebviewWindow, entry_id: String) -> Result<()> {
        request_widget_permission(&webview, WidgetPerm::Run)?;
        get_manager().launch_entry(&entry_id)
    }

    pub fn remove_jump_list_entry(entry_id: String) -> Result<()> {
        get_manager().remove_entry(&entry_id)
    }

    pub fn set_jump_list_entry_pinned(entry_id: String, pinned: bool) -> Result<()> {
        get_manager().set_entry_pinned(&entry_id, pinned)
    }
}
