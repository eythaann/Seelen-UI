use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::LazyLock,
    time::Duration,
};

use seelen_core::system_state::FolderType;

use crate::error::Result;

/// Bounds of the wait between two scans of a folder that keeps changing.
const MIN_RESCAN_WAIT: Duration = Duration::from_secs(5);
const MAX_RESCAN_WAIT: Duration = Duration::from_secs(5 * 60);
/// A folder without changes for this long after a scan is scanned at once on the next one.
const QUIET_PERIOD: Duration = Duration::from_secs(60);
/// Bounds of the pause in the changes that ends the wait early.
const MIN_PAUSE: Duration = Duration::from_secs(5);
const MAX_PAUSE: Duration = Duration::from_secs(15);

/// OS contract of the user folders module.
pub trait UserFoldersSystem: Sized + Send + Sync {
    /// Builds the native struct. Never fails: no OS calls here, resources are acquired in `init`.
    fn create() -> Self;

    /// Starts watching the given folders, reporting their changes through `on_event`.
    /// Watching is best effort: a folder that can't be watched is logged and skipped.
    /// Called once; the watchers live as long as `self`.
    fn init<F>(&mut self, folders: &[(FolderType, PathBuf)], on_event: F) -> Result<()>
    where
        F: Fn(UserFoldersEvent) + Send + Sync + 'static;

    /// Where the folder lives on this system, if it has one.
    fn folder_path(&self, folder: FolderType) -> Option<PathBuf>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UserFoldersEvent {
    FolderChanged { folder: FolderType },
}

/// How deep a folder is scanned: Recent is a flat folder of shortcuts, others are scanned up to
/// 5 levels deep to avoid exploding on large/deep folder trees.
pub fn max_scan_depth(folder: FolderType) -> usize {
    match folder {
        FolderType::Recent => 1,
        _ => 5,
    }
}

/// Time to keep between the last scan of a folder and the next one, given the previous wait.
/// A scan walks the whole tree and its result is sent to every widget, so the wait doubles while
/// changes keep coming (work queues, build outputs), but a single new file is shown at once.
/// Recent is a flat folder, scanning it is cheap.
pub fn next_rescan_wait(
    folder: FolderType,
    previous_wait: Duration,
    since_last_scan: Duration,
) -> Duration {
    if folder == FolderType::Recent || since_last_scan >= QUIET_PERIOD {
        return Duration::ZERO;
    }
    (previous_wait * 2).clamp(MIN_RESCAN_WAIT, MAX_RESCAN_WAIT)
}

/// What is left of `wait` (see [`next_rescan_wait`]). It ends early once the changes pause, so a
/// file added after a burst doesn't have to sit out the whole wait of that burst. The pause grows
/// with the wait, otherwise a change every few seconds would scan the folder each time.
pub fn remaining_wait(
    wait: Duration,
    since_last_scan: Duration,
    since_last_change: Duration,
) -> Duration {
    let pause = (wait / 20).clamp(MIN_PAUSE, MAX_PAUSE);
    let paused_for = since_last_change.min(since_last_scan);
    wait.saturating_sub(since_last_scan)
        .min(pause.saturating_sub(paused_for))
}

/// Whether creating, removing or renaming `path` can change the file list of the folder. Must
/// accept everything the scan lists. `may_be_dir` is only asked for names that are ignored as
/// files: a directory can have any name (v1.0) and still contain listed files.
pub fn is_relevant_change(
    base: &Path,
    path: &Path,
    folder: FolderType,
    may_be_dir: impl FnOnce() -> bool,
) -> bool {
    let Ok(relative) = path.strip_prefix(base) else {
        return true;
    };
    if relative.components().count() > max_scan_depth(folder)
        || relative.ancestors().any(is_ignored_entry)
    {
        return false;
    }
    !is_ignored_file(path) || may_be_dir()
}

/// Returns true if the entry should be excluded from the file list.
/// When applied to a directory, returning true prunes its entire subtree.
pub fn is_ignored_entry(path: &Path) -> bool {
    static IGNORED: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
        HashSet::from([
            // Dev artifact directories
            "node_modules",
            "target",
            "dist",
            "build",
            "out",
            "__pycache__",
            "venv",
            ".venv",
            "env",
            "vendor",
            // VCS
            ".git",
            ".svn",
            ".hg",
            // IDE/editor
            ".idea",
            ".vscode",
            ".next",
            // Cache
            ".cache",
            "cache",
            "Cache",
            // Windows system
            "$RECYCLE.BIN",
            "System Volume Information",
            "WindowsApps",
            "MicrosoftEdgeBackups",
        ])
    });

    path.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| IGNORED.contains(name))
}

pub fn is_ignored_file(path: &Path) -> bool {
    static IGNORED: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
        HashSet::from([
            // Temp / backup
            "ini",
            "dat",
            "bak",
            "tmp",
            "temp",
            "old",
            "swp",
            "save",
            // Crash / memory dumps
            "dmp",
            "blk",
            // In-progress downloads
            "download",
            "crdownload",
            "part",
            // Lock / pid files
            "lock",
            "pid",
            // Log files
            "log",
            // Database / cache files
            "db",
            "sqlite",
            "sqlite3",
            "ldb",
            // Build artifacts
            "obj",
            "pdb",
            "ilk",
            "exp",
            "iobj",
            "ipdb",
            // Windows shortcut noise (internet shortcuts, not file shortcuts)
            "url",
            // System / driver files
            "dll",
            "sys",
            "lib",
            "cat",
            "inf",
            "winmd",
            // Certificates & keys
            "pfx",
            "pem",
            "crl",
            "p7b",
            // Checksums
            "sha512",
            "sha256",
            "sha1",
            "md5",
            // Game / engine packages
            "pak",
            "pck",
            "vdf",
            // iTunes library metadata
            "itdb",
            "itl",
            // Compiled shader cache
            "fxo",
            // Numbered / no-semantic extension (autotools, Python dist)
            "0",
            "1",
            "2",
            "3",
            "4",
            "5",
            "6",
            "7",
            "8",
            "9",
            // Obscure image formats (raw scientific / legacy)
            "pbm",
            "pgm",
            "ppm",
            "ras",
            "sgi",
            "xbm",
            "xpm",
            // Obscure / legacy audio formats
            "8svx",
            "hcom",
            "sndt",
            "voc",
            "spx",
            "aifc",
        ])
    });

    let Some(extension) = path.extension() else {
        return true; // filter files without extension
    };

    let ext = extension.to_string_lossy().to_lowercase();

    // Backup files can have numbers in their name (e.g. 1, 2, 3, etc.)
    if ext.starts_with("bak") || ext.starts_with("backup") {
        return true;
    }

    IGNORED.contains(ext.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_relevant(relative: &str, folder: FolderType, may_be_dir: bool) -> bool {
        let base = Path::new("base");
        is_relevant_change(base, &base.join(relative), folder, || may_be_dir)
    }

    #[test]
    fn changes_deeper_than_the_scan_are_not_relevant() {
        assert!(is_relevant("a.txt", FolderType::Recent, false));
        assert!(!is_relevant("1/a.txt", FolderType::Recent, false));
        assert!(is_relevant("1/2/3/4/a.txt", FolderType::Documents, false));
        assert!(!is_relevant(
            "1/2/3/4/5/a.txt",
            FolderType::Documents,
            false
        ));
        assert!(!is_relevant("1/2/3/4/5/dir", FolderType::Documents, true));
    }

    #[test]
    fn changes_on_ignored_entries_are_not_relevant() {
        for path in ["node_modules", "node_modules/a.txt", "a/.git/b/c.txt"] {
            assert!(!is_relevant(path, FolderType::Documents, true), "{path}");
        }
        assert!(is_relevant(
            "my_node_modules/a.txt",
            FolderType::Documents,
            false
        ));
    }

    /// Only the names of the entries inside the folder count, not where the folder is.
    #[test]
    fn ignored_names_above_the_folder_do_not_matter() {
        let base = Path::new("build").join("base");
        let path = base.join("a.txt");
        assert!(is_relevant_change(
            &base,
            &path,
            FolderType::Documents,
            || false
        ));
    }

    /// The scan lists the files of hidden directories.
    #[test]
    fn changes_in_hidden_directories_are_relevant() {
        for path in [".hidden", ".hidden/a.txt", "a/.hidden/b/c.txt"] {
            assert!(is_relevant(path, FolderType::Documents, true), "{path}");
        }
    }

    #[test]
    fn ignored_file_names_are_only_relevant_for_directories() {
        for path in ["a.tmp", "a.TMP", "a.bak2", "v1.0", "no_extension"] {
            assert!(!is_relevant(path, FolderType::Documents, false), "{path}");
            assert!(is_relevant(path, FolderType::Documents, true), "{path}");
        }
        assert!(is_relevant("a.txt", FolderType::Documents, false));
    }

    #[test]
    fn a_change_outside_of_the_folder_is_relevant() {
        let path = Path::new("other").join("a.tmp");
        assert!(is_relevant_change(
            Path::new("base"),
            &path,
            FolderType::Documents,
            || false
        ));
    }

    #[test]
    fn a_change_after_a_quiet_period_does_not_wait() {
        for previous in [Duration::ZERO, MIN_RESCAN_WAIT, MAX_RESCAN_WAIT] {
            let wait = next_rescan_wait(FolderType::Documents, previous, QUIET_PERIOD);
            assert_eq!(wait, Duration::ZERO);
        }
    }

    #[test]
    fn the_wait_grows_while_changes_keep_coming() {
        let mut wait = Duration::ZERO;
        let mut waits = Vec::new();
        for _ in 0..8 {
            wait = next_rescan_wait(FolderType::Documents, wait, Duration::from_secs(1));
            waits.push(wait.as_secs());
        }
        assert_eq!(waits, [5, 10, 20, 40, 80, 160, 300, 300]);
    }

    #[test]
    fn a_file_added_after_a_burst_is_shown_within_seconds() {
        let secs = Duration::from_secs;
        // added 1 s after the last scan of the burst
        let wait = next_rescan_wait(FolderType::Documents, MAX_RESCAN_WAIT, secs(1));
        assert_eq!(wait, MAX_RESCAN_WAIT);
        assert_eq!(remaining_wait(wait, secs(1), secs(0)), MAX_PAUSE);
        assert_eq!(remaining_wait(wait, secs(16), secs(15)), Duration::ZERO);
        // another one during the wait only restarts the pause
        assert_eq!(remaining_wait(wait, secs(16), secs(5)), secs(10));
    }

    #[test]
    fn changes_without_a_pause_wait_until_the_end() {
        let secs = Duration::from_secs;
        assert_eq!(
            remaining_wait(MAX_RESCAN_WAIT, secs(290), secs(1)),
            secs(10)
        );
        assert_eq!(
            remaining_wait(MAX_RESCAN_WAIT, secs(300), secs(1)),
            Duration::ZERO
        );
    }

    /// A change made during a scan is older than the scan, but the folder still gets a rest.
    #[test]
    fn the_pause_is_counted_from_the_last_scan_at_least() {
        let secs = Duration::from_secs;
        assert_eq!(remaining_wait(secs(20), secs(0), secs(30)), MIN_PAUSE);
    }

    #[test]
    fn no_wait_has_nothing_left() {
        let left = remaining_wait(Duration::ZERO, Duration::ZERO, Duration::ZERO);
        assert_eq!(left, Duration::ZERO);
    }

    #[test]
    fn recent_never_waits() {
        let wait = next_rescan_wait(FolderType::Recent, MAX_RESCAN_WAIT, Duration::ZERO);
        assert_eq!(wait, Duration::ZERO);
    }
}
