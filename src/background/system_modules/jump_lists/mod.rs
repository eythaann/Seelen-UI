mod application;
mod domain;

use std::path::PathBuf;

use seelen_core::system_state::{AppJumpList, JumpListEntry, RelaunchArguments};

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
        app_path: Option<PathBuf>,
        app_args: Option<RelaunchArguments>,
        app_umid: Option<String>,
    ) -> Result<()> {
        request_widget_permission(&webview, WidgetPerm::Run)?;
        let app_args = app_args.map(|args| args.to_string());
        JumpListsManager::instance().launch_entry(
            &entry,
            app_path.as_deref(),
            app_args.as_deref(),
            app_umid.as_deref(),
        )
    }

    pub fn remove_jump_list_entry(entry: JumpListEntry) -> Result<bool> {
        JumpListsManager::instance().remove_entry(&entry)
    }
}
