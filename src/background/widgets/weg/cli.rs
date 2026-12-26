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

/// Directory name used by Scoop (and others) to point to the active version of an app.
const JUNCTION_ALIAS: &str = "current";

/// Matches directory names that hold a version, mirrors `VERSION_SEGMENT` in
/// `src/ui/svelte/weg/state/executablePath.ts`.
static VERSION_SEGMENT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"^(?:[a-z0-9]+[-_.])*v?\d+(?:\.\d+)+(?:[-+_.]?[a-z0-9]+)*$")
        .expect("version segment regex should be valid")
});

/// Mirrors `getWindowsForItem` from the frontend (`windows.svelte.ts`).
///
/// Grouping rules:
///   1. Window has a umid  → matched only by exact umid equality. Path is not used.
///      If no item has that umid, a new item will be created for it.
///   2. Window has no umid → matched by path (item.relaunch.command or item.path), resolving
///      junction aliases and versioned directories the same way running executables do.
///
/// note: on update of this function check src\ui\svelte\weg\state\windows.svelte.ts and
/// executablePath.ts, all should work the same
fn get_windows_for_item<'a>(
    item: &WegItemData,
    interactables: &'a [UserAppWindow],
) -> Vec<&'a UserAppWindow> {
    let item_command = item.relaunch.as_ref().map(|r| r.command.as_str());
    let item_path = item.path.to_string_lossy();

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
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();

            if win_path.is_empty() {
                return false;
            }

            item_command.is_some_and(|command| executable_paths_match(command, &win_path))
                || executable_paths_match(&item_path, &win_path)
        })
        .collect()
}

fn executable_path_segments(path: &str) -> Vec<String> {
    let value = path.trim().replace('/', "\\").to_lowercase();
    let value = value.strip_prefix("\\\\?\\").unwrap_or(&value);
    value
        .split('\\')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Whether both paths point to the same executable, even through a junction or another version.
///
/// Windows reports the image path of a running process with junctions resolved, so a pinned item
/// path like `<app>\current\app.exe` (junction) or `<app>\2.43.0\app.exe` (previous version) must
/// match the running `<app>\2.43.1\app.exe`.
fn executable_paths_match(a: &str, b: &str) -> bool {
    let left = executable_path_segments(a);
    let right = executable_path_segments(b);
    if left.is_empty() || left.len() != right.len() {
        return false;
    }

    // the executable file name must always match exactly, version rules only apply to directories
    let last = left.len() - 1;
    if left[last] != right[last] {
        return false;
    }

    for i in 0..last {
        let l = left[i].as_str();
        let r = right[i].as_str();
        if l == r {
            continue;
        }
        let l_version = VERSION_SEGMENT.is_match(l);
        let r_version = VERSION_SEGMENT.is_match(r);
        if l_version && r_version {
            continue;
        }
        if (l == JUNCTION_ALIAS && r_version) || (r == JUNCTION_ALIAS && l_version) {
            continue;
        }
        return false;
    }
    true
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_same_path_ignoring_case_and_separators() {
        assert!(executable_paths_match(
            r"C:\Apps\Foo\Foo.exe",
            "c:/apps/foo/FOO.EXE"
        ));
        assert!(executable_paths_match(
            r"\\?\C:\Apps\Foo\Foo.exe",
            r"C:\Apps\Foo\Foo.exe"
        ));
    }

    #[test]
    fn matches_previous_version_directory() {
        let old = r"C:\Users\me\scoop\apps\antigravity\2.43.0\Antigravity.exe";
        let current = r"C:\Users\me\scoop\apps\antigravity\2.43.1\Antigravity.exe";
        assert!(executable_paths_match(old, current));
    }

    #[test]
    fn matches_junction_alias_to_versioned_directory() {
        let junction = r"C:\Users\me\scoop\apps\antigravity\current\Antigravity.exe";
        let resolved = r"C:\Users\me\scoop\apps\antigravity\2.43.1\Antigravity.exe";
        assert!(executable_paths_match(junction, resolved));
    }

    #[test]
    fn does_not_match_other_executables_or_app_directories() {
        assert!(!executable_paths_match(
            r"C:\Apps\Foo\2.0\Foo.exe",
            r"C:\Apps\Foo\2.1\Bar.exe"
        ));
        assert!(!executable_paths_match(
            r"C:\Apps\Foo\2.0\Foo.exe",
            r"C:\Apps\Bar\2.1\Foo.exe"
        ));
        assert!(!executable_paths_match(
            r"C:\Apps\Foo\1.0\bin\Foo.exe",
            r"C:\Apps\Foo\2.0\other\Foo.exe"
        ));
        assert!(!executable_paths_match(
            r"C:\Apps\Foo\current\Foo.exe",
            r"C:\Apps\Foo\Tools\Foo.exe"
        ));
        assert!(!executable_paths_match("", r"C:\Apps\Foo\Foo.exe"));
    }
}
