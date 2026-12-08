pub mod bond;
pub mod constants;
pub mod discord;
pub mod event_manager;
pub mod integrity;
pub mod keyed_debounce;
pub mod lock_free;
pub mod updater;

use std::{
    fs::{File, create_dir_all},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

use crate::error::Result;

static ATOMIC_WRITE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `content` to `path` atomically: writes to a sibling temporary file first,
/// syncs to disk, then renames into place. This guarantees the target file is
/// never left empty or partially written, even if the process is killed mid-write.
///
/// The temporary file name is unique per call. Two concurrent writers of the same
/// target (e.g. one dock webview per monitor saving its state at the same time)
/// used to share a single `.tmp` file: the first rename moved it away and the
/// second one failed with `NotFound`.
pub fn atomic_write_file(path: &Path, content: &[u8]) -> Result<()> {
    let dir = path.parent().ok_or("Path has no parent directory")?;
    create_dir_all(dir)?;

    let file_name = path
        .file_name()
        .ok_or("Path has no file name")?
        .to_string_lossy();
    let tmp_path = path.with_file_name(format!(
        "{file_name}.{}.{}.tmp",
        std::process::id(),
        ATOMIC_WRITE_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));

    let mut file = File::create(&tmp_path)?;
    file.write_all(content)?;
    file.flush()?;
    file.sync_all()?;
    drop(file); // must close before rename on Windows
    if let Err(err) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(err.into());
    }
    Ok(())
}

/// Useful when spawning threads that will allocate a loop or some other blocking operation
pub fn spawn_named_thread<F, T>(id: &str, cb: F) -> std::thread::JoinHandle<T>
where
    F: FnOnce() -> T,
    F: Send + 'static,
    T: Send + 'static,
{
    let thread = std::thread::Builder::new()
        .name(format!("SLU - {id}"))
        .spawn(cb);
    match thread {
        Ok(handle) => handle,
        Err(e) => panic!("Failed to spawn thread: {e}"),
    }
}

/// intended to work as converFileToSrc in JS side using tauri library
pub fn convert_file_to_src(path: &Path) -> String {
    #[cfg(any(windows, target_os = "android"))]
    let base = "http://asset.localhost/";
    #[cfg(not(any(windows, target_os = "android")))]
    let base = "asset://localhost/";
    let path = path
        .canonicalize()
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_string();
    let encoded = urlencoding::encode(&path);
    format!("{base}{encoded}")
}

pub fn now_timestamp_as_millis() -> u64 {
    let start = SystemTime::now();
    let since_the_epoch = start
        .duration_since(UNIX_EPOCH)
        .expect("Time went backwards");
    since_the_epoch.as_secs() * 1000 + since_the_epoch.subsec_nanos() as u64 / 1_000_000
}

/// Generates unique hex names for **files and folders** created by the app
/// (downloaded assets, extracted icons, thumbnails, wallpaper folders, etc.).
///
/// This is NOT meant to be used as a real resource/entity ID: for that use `uuid::Uuid`.
///
/// The generator is seeded once per session with the current time in milliseconds (on first
/// call) and every call returns the previous value + 1. This makes every name of a session
/// unique even when called in a tight loop (#1965), and easy to trace while debugging: all
/// the files created in the same session share the same seed and are sorted by creation.
pub fn date_based_hex_id() -> String {
    static GENERATOR: LazyLock<AtomicU64> =
        LazyLock::new(|| AtomicU64::new(now_timestamp_as_millis()));
    let id = GENERATOR.fetch_add(1, Ordering::Relaxed);
    format!("{id:x}")
}

pub fn get_parts_of_inline_command(cmd: &str) -> (String, Option<String>) {
    let start_double_quoted = cmd.starts_with("\"");
    if start_double_quoted || cmd.starts_with("'") {
        let delimiter = if start_double_quoted { '"' } else { '\'' };
        let mut parts = cmd.split(['"', '\'']).filter(|s| !s.is_empty());

        let program = parts.next().unwrap_or_default().trim().to_owned();
        let args = cmd
            .trim_start_matches(&format!("{delimiter}{program}{delimiter}"))
            .trim()
            .to_owned();
        return (program, if args.is_empty() { None } else { Some(args) });
    }

    let cmd_as_path = PathBuf::from(cmd);
    if cmd_as_path.exists() {
        let program = cmd_as_path.to_string_lossy().to_string();
        return (program, None);
    }

    let mut parts = cmd.split(" ").filter(|s| !s.is_empty());
    let program = parts.next().unwrap_or_default().trim().to_owned();
    let args = cmd.trim_start_matches(&program).trim().to_owned();
    (program, if args.is_empty() { None } else { Some(args) })
}

#[macro_export]
macro_rules! measure {
    ($name:literal, $expr:expr) => {{
        let start = std::time::Instant::now();
        let result = $expr;
        let elapsed = start.elapsed();
        log::debug!("[measure] {}: {:.2?}", $name, elapsed);
        result
    }};
}

pub fn collect_files(dir: &Path) -> Vec<PathBuf> {
    walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_map(std::result::Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|entry| entry.into_path())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_based_hex_id_is_unique_in_tight_loops() {
        let ids: std::collections::HashSet<String> =
            (0..1000).map(|_| date_based_hex_id()).collect();
        assert_eq!(ids.len(), 1000);
    }
}
