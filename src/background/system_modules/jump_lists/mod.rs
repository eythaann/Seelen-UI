mod application;
mod domain;

use std::path::PathBuf;

use seelen_core::system_state::{AppJumpList, JumpListEntry};

use crate::{
    error::Result,
    widgets::permissions::{WidgetPerm, request_widget_permission},
};

use self::application::JumpListsManager;

impl crate::tauri_handlers::Handlers {
    pub fn get_app_jump_list(path: Option<PathBuf>, umid: Option<String>) -> Result<AppJumpList> {
        JumpListsManager::instance().get_jump_list(path.as_deref(), umid.as_deref())
    }

    pub fn launch_jump_list_entry(
        webview: tauri::WebviewWindow,
        entry: JumpListEntry,
    ) -> Result<()> {
        request_widget_permission(&webview, WidgetPerm::Run)?;
        JumpListsManager::instance().launch_entry(&entry)
    }

    pub fn remove_jump_list_entry(entry: JumpListEntry) -> Result<bool> {
        JumpListsManager::instance().remove_entry(&entry)
    }
}
