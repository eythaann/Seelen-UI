pub use slu_ipc::commands::WegCli;
use slu_ipc::commands::WegCommand;

use seelen_core::{
    state::{WegItem, WegItemData},
    system_state::UserAppWindow,
};

use crate::{
    error::Result,
    platform::{
        shell,
        window::{Window, WindowState},
    },
    state::WEG_ITEMS_MANAGER,
    system_modules::apps::UserAppsManager,
};

/// Mirrors `getWindowsForItem` from the frontend (`windows.ts`).
///
/// Grouping rules:
///   1. Window has a umid  → matched only by exact umid equality. Path is not used.
///      If no item has that umid, a new item will be created for it.
///   2. Window has no umid → matched by exact path (item.relaunch.command, or item.path when
///      the item has no umid).
///
/// note: on update of this function check src\ui\svelte\weg\state\dockWindows.ts both should work the same
fn get_windows_for_item<'a>(
    item: &WegItemData,
    interactables: &'a [UserAppWindow],
) -> Vec<&'a UserAppWindow> {
    let item_command = item.relaunch.as_ref().map(|r| r.command.to_lowercase());
    let item_path = match item.umid {
        Some(_) => None,
        None => Some(item.path.to_string_lossy().to_lowercase()),
    };

    interactables
        .iter()
        .filter(|w| {
            if w.umid.is_some() {
                return item.umid == w.umid;
            }

            let win_path = w
                .process
                .path
                .as_ref()
                .map(|p| p.to_string_lossy().to_lowercase())
                .unwrap_or_default();

            if win_path.is_empty() {
                return false;
            }

            item_command.as_deref() == Some(win_path.as_str())
                || item_path.as_deref() == Some(win_path.as_str())
        })
        .collect()
}

pub fn process(cmd: WegCli) -> Result<()> {
    #[allow(irrefutable_let_patterns)]
    if let WegCommand::ForegroundOrRunApp { index } = cmd.subcommand {
        let weg_items = WEG_ITEMS_MANAGER.get();

        let all_items: Vec<&WegItem> = weg_items
            .left
            .iter()
            .chain(weg_items.center.iter())
            .chain(weg_items.right.iter())
            .filter(|item| matches!(item, WegItem::AppOrFile(_)))
            .collect();

        if all_items.len() <= index {
            return Ok(());
        }

        let WegItem::AppOrFile(inner_data) = all_items[index] else {
            return Ok(());
        };

        let interactables = UserAppsManager::instance().interactable_windows.to_vec();
        let windows = get_windows_for_item(inner_data, &interactables);

        if windows.is_empty() {
            let command = inner_data
                .relaunch
                .as_ref()
                .map(|r| r.command.clone())
                .unwrap_or_else(|| inner_data.path.to_string_lossy().to_string());
            let args = inner_data
                .relaunch
                .as_ref()
                .and_then(|r| r.args.as_ref())
                .map(|a| a.to_string());
            let working_dir = inner_data
                .relaunch
                .as_ref()
                .and_then(|r| r.working_dir.clone());
            shell::execute(&command, args.as_deref(), working_dir.as_deref(), false)?;
        } else {
            let focused = windows
                .iter()
                .find(|w| Window::from(w.id.handle).is_focused());
            if let Some(w) = focused {
                Window::from(w.id.handle).set_state_async(WindowState::Minimized)?;
            } else if let Some(w) = windows.first() {
                let window = Window::from(w.id.handle);
                if window.is_window() {
                    window.unminimize()?;
                    window.focus()?;
                }
            }
        }
    }
    Ok(())
}
