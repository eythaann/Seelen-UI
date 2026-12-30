use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use notify_debouncer_full::{
    Config, DebounceEventResult, DebouncedEvent, Debouncer, NoCache, new_debouncer_opt,
    notify::{
        EventKind, ReadDirectoryChangesWatcher, RecursiveMode,
        event::{ModifyKind, RenameMode},
    },
};
use seelen_core::system_state::FolderType;
use tauri::Manager;

use crate::{
    app::get_app_handle,
    error::Result,
    system_modules::user_folders::domain::{
        UserFoldersEvent, UserFoldersSystem, is_relevant_change,
    },
};

const WATCHER_DEBOUNCE: Duration = Duration::from_secs(1);

/// No file id cache: it is only needed to pair renames, and building it opens every file of the
/// tree.
type FolderWatcher = Debouncer<ReadDirectoryChangesWatcher, NoCache>;

pub struct WindowsUserFolders {
    /// One per watched folder, dropping them stops the watching.
    watchers: Vec<FolderWatcher>,
}

impl UserFoldersSystem for WindowsUserFolders {
    fn create() -> Self {
        Self {
            watchers: Vec::new(),
        }
    }

    fn init<F>(&mut self, folders: &[(FolderType, PathBuf)], on_event: F) -> Result<()>
    where
        F: Fn(UserFoldersEvent) + Send + Sync + 'static,
    {
        let on_event = Arc::new(on_event);
        for (folder, path) in folders {
            match watch_folder(*folder, path, on_event.clone()) {
                Ok(watcher) => self.watchers.push(watcher),
                Err(err) => {
                    log::error!("Failed to watch user folder {folder:?} ({path:?}): {err:?}")
                }
            }
        }
        Ok(())
    }

    fn folder_path(&self, folder: FolderType) -> Option<PathBuf> {
        let resolver = get_app_handle().path();
        match folder {
            FolderType::Recent => {
                Some(resolver.data_dir().ok()?.join("Microsoft\\Windows\\Recent"))
            }
            FolderType::Desktop => resolver.desktop_dir().ok(),
            FolderType::Downloads => resolver.download_dir().ok(),
            FolderType::Documents => resolver.document_dir().ok(),
            FolderType::Pictures => resolver.picture_dir().ok(),
            FolderType::Videos => resolver.video_dir().ok(),
            FolderType::Music => resolver.audio_dir().ok(),
        }
    }
}

fn watch_folder<F>(folder: FolderType, path: &PathBuf, on_event: Arc<F>) -> Result<FolderWatcher>
where
    F: Fn(UserFoldersEvent) + Send + Sync + 'static,
{
    let base = path.clone();
    let mut debouncer = new_debouncer_opt::<_, ReadDirectoryChangesWatcher, NoCache>(
        Config::default().with_timeout(WATCHER_DEBOUNCE),
        move |result: DebounceEventResult| match result {
            Ok(events) => {
                if events.iter().any(|e| changes_content(e, &base, folder)) {
                    on_event(UserFoldersEvent::FolderChanged { folder });
                }
            }
            Err(errors) => {
                log::error!("Folder Watcher Error for {folder:?}: {errors:?}");
                // changes may have been lost
                on_event(UserFoldersEvent::FolderChanged { folder });
            }
        },
        NoCache,
    )?;
    debouncer.watch(path, RecursiveMode::Recursive)?;
    Ok(debouncer)
}

/// The content is a list of paths, so writing to an existing file never changes it.
fn changes_content(event: &DebouncedEvent, base: &Path, folder: FolderType) -> bool {
    if event.need_rescan() {
        return true;
    }
    let appeared = match event.kind {
        EventKind::Access(_) => return false,
        EventKind::Modify(ModifyKind::Name(mode)) => mode == RenameMode::To,
        EventKind::Modify(_) => return false,
        kind => kind.is_create(),
    };
    // what a path was can't be asked once it is gone, so it counts as a possible directory
    event
        .paths
        .iter()
        .any(|path| is_relevant_change(base, path, folder, || !appeared || !path.is_file()))
}
