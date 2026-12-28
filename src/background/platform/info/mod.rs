//! Information about the OS and the way Seelen UI is installed/running on it.

#[cfg(windows)]
mod windows;

#[cfg(windows)]
use self::windows as imp;

#[cfg(windows)]
#[allow(unused_imports)]
pub use self::windows::{get_fixed_runtime_path, is_windows_10};

use seelen_core::system_state::{BundleType, DistributionChannel, InstallInfo};

/// Resolves at runtime how this instance was built, packaged and distributed. Exposed to the UI
/// through the `get_installation_information` command.
pub fn get_install_info() -> InstallInfo {
    InstallInfo {
        build_profile: if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        }
        .to_owned(),
        is_dev: crate::is_local_dev(),
        bundled_using: detect_bundle_type(),
        distributed_by: detect_distribution_channel(),
        is_fixed_runtime: has_fixed_runtime(),
        // `tauri::webview_version` already resolves this per-platform.
        webview_version: tauri::webview_version().unwrap_or_else(|_| "unknown".to_owned()),
    }
}

/// Both NSIS and portable runs run the exact same binary, so each packaged distribution is
/// recognized by a file it alone ships next to the executable (MSIX's `AppxManifest.xml`, NSIS's
/// `uninstall.exe`); a portable build has neither.
fn detect_bundle_type() -> BundleType {
    // `was_installed_using_msix` (manifest next to the exe), not `is_running_as_appx`: the latter
    // reports package *identity*, which elevated/service relaunches lose even on an MSIX install.
    if was_installed_using_msix() {
        BundleType::Msix
    } else if was_installed_using_nsis() {
        BundleType::Nsis
    } else {
        BundleType::Portable
    }
}

fn detect_distribution_channel() -> DistributionChannel {
    // Same single binary for every channel: Steam is told apart by the Steamworks DLL shipped only
    // in its depot (the binary delay-loads it, so the other channels run without it).
    if is_steam_distribution() {
        DistributionChannel::Steam
    } else if was_installed_using_msix() {
        DistributionChannel::MsStore
    } else {
        DistributionChannel::Portable
    }
}

/// The webview runtime is a fixed version bundled with the app instead of the one installed on
/// the system.
pub fn has_fixed_runtime() -> bool {
    imp::has_fixed_runtime()
}

/// Seelen UI is running inside an OS app package (Windows: APPX/MSIX).
pub fn is_running_as_appx() -> bool {
    imp::is_running_as_appx()
}

/// Seelen UI was installed through an OS app package (Windows: MSIX), even if this process was
/// started outside of it.
pub fn was_installed_using_msix() -> bool {
    imp::was_installed_using_msix()
}

/// Seelen UI was installed through the NSIS setup installer (its `uninstall.exe` sits next to the
/// executable).
pub fn was_installed_using_nsis() -> bool {
    imp::was_installed_using_nsis()
}

/// Seelen UI was distributed through Steam (the Steamworks redistributable, shipped only in the
/// Steam depot, sits next to the executable). OS-agnostic: just a file check next to the binary.
pub fn is_steam_distribution() -> bool {
    static CACHE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CACHE.get_or_init(|| {
        // The binary delay-loads this DLL, so every other distribution runs fine without it (a
        // single build serves all channels).
        std::env::current_exe().is_ok_and(|p| p.with_file_name("steam_api64.dll").exists())
    })
}
