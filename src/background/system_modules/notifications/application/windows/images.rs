//! Keeps a copy of the toast images that apps write to the temp folder.
//!
//! Apps like ChatGPT delete them after the toast was shown, but the notification stays in the
//! list, so its image would be missing by the time the panel is opened.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use crate::{error::Result, utils::constants::SEELEN_COMMON};

/// Windows drops the notifications of an app after 3 days by default.
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The file to load for a toast image, `None` if it doesn't exist anymore.
pub fn resolve(source: &Path) -> Option<PathBuf> {
    resolve_in(source, &std::env::temp_dir(), &cache_dir())
}

/// Removes the copies that no notification can be using anymore.
pub fn remove_expired() {
    if let Err(err) = remove_older_than(&cache_dir(), MAX_AGE) {
        log::warn!("Failed to clean the notification images: {err}");
    }
}

fn cache_dir() -> PathBuf {
    SEELEN_COMMON.app_cache_dir().join("notification-images")
}

fn resolve_in(source: &Path, temp_dir: &Path, cache_dir: &Path) -> Option<PathBuf> {
    let copy = cache_dir.join(copy_name(source));
    if !source.exists() {
        return copy.exists().then_some(copy);
    }
    if !is_inside(source, temp_dir) {
        return Some(source.to_path_buf());
    }
    // not `fs::copy`, which also copies the modification date used by `remove_expired`
    let result = fs::create_dir_all(cache_dir)
        .and_then(|_| fs::read(source))
        .and_then(|bytes| fs::write(&copy, bytes));
    match result {
        Ok(_) => Some(copy),
        Err(err) => {
            log::warn!("Failed to keep the notification image: {err}");
            Some(source.to_path_buf())
        }
    }
}

/// Compares the canonical paths, as the temp folder can be given as a short (8.3) path.
fn is_inside(path: &Path, dir: &Path) -> bool {
    match (path.canonicalize(), dir.canonicalize()) {
        (Ok(path), Ok(dir)) => path.starts_with(dir),
        _ => false,
    }
}

/// Depends only on the source path, so the copy can be found once the source was deleted.
fn copy_name(source: &Path) -> String {
    let mut hasher = DefaultHasher::new();
    source
        .to_string_lossy()
        .replace('/', "\\")
        .to_lowercase()
        .hash(&mut hasher);
    let extension = source.extension().unwrap_or_default().to_string_lossy();
    format!("{:016x}.{extension}", hasher.finish())
}

fn remove_older_than(dir: &Path, max_age: Duration) -> Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    let now = SystemTime::now();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let modified = entry.metadata()?.modified()?;
        if now.duration_since(modified).is_ok_and(|age| age > max_age) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDirs {
        root: PathBuf,
        temp: PathBuf,
        cache: PathBuf,
    }

    impl TestDirs {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("slu-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let (temp, cache) = (root.join("temp"), root.join("cache"));
            fs::create_dir_all(&temp).unwrap();
            Self { root, temp, cache }
        }
    }

    impl Drop for TestDirs {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn temp_image_survives_the_deletion_of_its_source() {
        let dirs = TestDirs::new("survives");
        let source = dirs.temp.join("a.tmp.png");
        fs::write(&source, b"image").unwrap();

        let copy = resolve_in(&source, &dirs.temp, &dirs.cache).unwrap();
        assert!(copy.starts_with(&dirs.cache));
        fs::remove_file(&source).unwrap();

        assert_eq!(
            resolve_in(&source, &dirs.temp, &dirs.cache),
            Some(copy.clone())
        );
        assert_eq!(fs::read(copy).unwrap(), b"image");
    }

    #[test]
    fn image_outside_of_temp_is_not_copied() {
        let dirs = TestDirs::new("outside");
        let source = dirs.root.join("icon.png");
        fs::write(&source, b"image").unwrap();

        assert_eq!(
            resolve_in(&source, &dirs.temp, &dirs.cache),
            Some(source.clone())
        );
        assert!(!dirs.cache.exists());
    }

    #[test]
    fn missing_image_without_copy_is_none() {
        let dirs = TestDirs::new("missing");
        let source = dirs.temp.join("gone.png");
        assert_eq!(resolve_in(&source, &dirs.temp, &dirs.cache), None);
    }

    #[test]
    fn only_expired_copies_are_removed() {
        let dirs = TestDirs::new("expired");
        let file = dirs.temp.join("a.png");
        fs::write(&file, b"image").unwrap();

        remove_older_than(&dirs.temp, MAX_AGE).unwrap();
        assert!(file.exists());

        std::thread::sleep(Duration::from_millis(20));
        remove_older_than(&dirs.temp, Duration::ZERO).unwrap();
        assert!(!file.exists());
    }
}
