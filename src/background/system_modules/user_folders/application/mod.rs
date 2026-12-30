#[cfg(windows)]
mod windows;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        LazyLock, Once,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use seelen_core::system_state::FolderType;

use crate::{error::ResultLogExt, event_manager, utils::lock_free::TracedMutex};

use super::domain::{
    UserFoldersEvent, UserFoldersSystem, is_ignored_entry, is_ignored_file, max_scan_depth,
    next_rescan_wait, remaining_wait,
};

#[cfg(windows)]
type Platform = windows::WindowsUserFolders;

/// Set once the first (potentially slow, huge/deep trees or slow/unavailable paths)
/// indexing of the known user folders has finished.
static INITIALIZED: AtomicBool = AtomicBool::new(false);

pub struct UserFoldersManager {
    platform: Platform,
    folders: TracedMutex<HashMap<FolderType, FolderDetails>>,
}

event_manager!(UserFoldersManager, UserFoldersEvent);

impl UserFoldersManager {
    /// Blocks until the folders are indexed, prefer [`Self::is_initialized`] + this, or
    /// [`Self::init_in_background`], on paths that shouldn't wait (like IPC commands).
    pub fn instance() -> &'static Self {
        static MANAGER: LazyLock<UserFoldersManager> = LazyLock::new(|| {
            let mut m = UserFoldersManager::create();
            m.init();
            INITIALIZED.store(true, Ordering::Release);
            m
        });
        &MANAGER
    }

    /// Indexing the known user folders scans and starts watching all of them, which on
    /// some systems takes a long time (huge trees, slow/unavailable paths). Doing that
    /// lazily from an IPC command left widgets waiting forever on `get_user_folder_content`,
    /// so the work is done once on a background thread instead.
    pub fn init_in_background() {
        static SPAWNED: Once = Once::new();
        SPAWNED.call_once(|| {
            std::thread::spawn(|| {
                let _ = Self::instance();
                // widgets that got an empty list while this was running are updated by these
                for &folder in FolderType::values() {
                    Self::send(UserFoldersEvent::FolderChanged { folder });
                }
            });
        });
    }

    pub fn is_initialized() -> bool {
        INITIALIZED.load(Ordering::Acquire)
    }

    fn create() -> Self {
        Self {
            platform: Platform::create(),
            folders: TracedMutex::new(HashMap::new()),
        }
    }

    /// Infallible on purpose: folders that can't be read or watched are skipped or degraded,
    /// so a broken folder never leaves the others unindexed.
    fn init(&mut self) {
        let mut found = Vec::new();
        for &folder in FolderType::values() {
            let Some(path) = self.platform.folder_path(folder) else {
                continue;
            };
            if !path.is_dir() {
                log::warn!("Skipping user folder {folder:?}, missing directory: {path:?}");
                continue;
            }
            found.push((folder, path));
        }

        // watching starts before the scan, or changes made in between would be missed; their events
        // wait on `instance` until this finishes
        self.platform
            .init(&found, Self::on_platform_event)
            .log_error();

        let mut folders = HashMap::new();
        for (folder, path) in &found {
            let content = scan_folder(path, *folder);
            folders.insert(
                *folder,
                FolderDetails {
                    path: path.clone(),
                    content,
                    scanned_at: Instant::now(),
                    rescan_wait: Duration::ZERO,
                    changed: false,
                    changed_at: Instant::now(),
                    reloading: false,
                },
            );
        }
        *self.folders.lock() = folders;
    }

    fn on_platform_event(event: UserFoldersEvent) {
        match event {
            UserFoldersEvent::FolderChanged { folder } => {
                Self::instance().schedule_reload(folder);
            }
        }
    }

    /// Scans the folder again on its own thread, waiting first if it keeps changing. There is one
    /// thread per folder at most, so an older scan never overwrites the result of a newer one.
    fn schedule_reload(&self, folder: FolderType) {
        {
            let mut folders = self.folders.lock();
            let Some(details) = folders.get_mut(&folder) else {
                return;
            };
            details.changed = true;
            details.changed_at = Instant::now();
            if details.reloading {
                return;
            }
            details.reloading = true;
        }
        std::thread::spawn(move || {
            let manager = Self::instance();
            while manager.prepare_reload(folder) {
                // changes made while sleeping can move the end of the wait, so it is asked again
                while let Some(left) = manager.time_to_reload(folder) {
                    std::thread::sleep(left);
                }
                if manager.reload_folder(folder) {
                    Self::send(UserFoldersEvent::FolderChanged { folder });
                }
            }
        });
    }

    /// Sets the wait of the next scan. Returns false, ending the reloads, if nothing changed since
    /// the last scan started.
    fn prepare_reload(&self, folder: FolderType) -> bool {
        let mut folders = self.folders.lock();
        let Some(details) = folders.get_mut(&folder) else {
            return false;
        };
        if !details.changed {
            details.reloading = false;
            return false;
        }
        let since_last_scan = details.scanned_at.elapsed();
        details.rescan_wait = next_rescan_wait(folder, details.rescan_wait, since_last_scan);
        true
    }

    /// `None` once the next scan can start.
    fn time_to_reload(&self, folder: FolderType) -> Option<Duration> {
        let folders = self.folders.lock();
        let details = folders.get(&folder)?;
        let left = remaining_wait(
            details.rescan_wait,
            details.scanned_at.elapsed(),
            details.changed_at.elapsed(),
        );
        (!left.is_zero()).then_some(left)
    }

    /// Returns false if the folder is not indexed or its content is still the same.
    fn reload_folder(&self, folder: FolderType) -> bool {
        let path = {
            let mut folders = self.folders.lock();
            let Some(details) = folders.get_mut(&folder) else {
                return false;
            };
            // cleared before scanning, so a change made during the scan causes another one
            details.changed = false;
            details.path.clone()
        };
        // scanning can be slow, so it is done without holding the lock
        let content = scan_folder(&path, folder);
        let mut folders = self.folders.lock();
        let Some(details) = folders.get_mut(&folder) else {
            return false;
        };
        details.scanned_at = Instant::now();
        if details.content == content {
            return false;
        }
        details.content = content;
        true
    }

    pub fn folder_content(&self, folder: FolderType) -> Vec<PathBuf> {
        self.folders
            .lock()
            .get(&folder)
            .map(|details| details.content.clone())
            .unwrap_or_default()
    }
}

#[derive(Debug)]
struct FolderDetails {
    path: PathBuf,
    content: Vec<PathBuf>,
    scanned_at: Instant,
    /// Last wait used between two scans, see [`next_rescan_wait`].
    rescan_wait: Duration,
    /// Something changed since the last scan started.
    changed: bool,
    changed_at: Instant,
    /// A thread is already taking care of the changes.
    reloading: bool,
}

/// Files of the folder, skipping the ignored entries. Whatever is listed here must be accepted by
/// `is_relevant_change`, or its changes would be missed.
fn scan_folder(base_path: &Path, folder: FolderType) -> Vec<PathBuf> {
    walkdir::WalkDir::new(base_path)
        .follow_links(false)
        .max_depth(max_scan_depth(folder))
        .into_iter()
        .filter_entry(|e| !is_ignored_entry(e.path()))
        .filter_map(|e| e.ok())
        // the walk already knows the type, asking the disk again for each file is slow
        .filter(|entry| {
            let kind = entry.file_type();
            kind.is_file() || (kind.is_symlink() && entry.path().is_file())
        })
        .map(|entry| entry.into_path())
        .filter(|path| !is_ignored_file(path))
        .collect()
}
