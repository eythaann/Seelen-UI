mod bluetooth;
mod clipboard;
mod components;
mod fonts;
mod jump_list;
mod language;
mod media;
mod monitors;
mod network;
mod night_light;
mod notification;
mod power;
mod radios;
mod session;
mod system_settings_index;
mod trash_bin;
mod tray;
mod ui_colors;
mod user;
mod user_apps;
mod win_explorer;
mod window_identity;
mod window_state;

pub use bluetooth::*;
pub use clipboard::*;
pub use components::*;
pub use fonts::*;
pub use jump_list::*;
pub use language::*;
pub use media::*;
pub use monitors::*;
pub use network::*;
pub use night_light::*;
pub use notification::*;
pub use power::*;
pub use radios::*;
pub use session::*;
pub use system_settings_index::*;
pub use trash_bin::*;
pub use tray::*;
pub use ui_colors::*;
pub use user::*;
pub use user_apps::*;
pub use win_explorer::*;
pub use window_identity::*;
pub use window_state::*;

/// Describes how this running instance of Seelen UI was built, packaged and distributed. Resolved
/// at runtime (see the `get_installation_information` command) so widgets can gate behaviour per
/// channel (e.g. hide the self-updater on Steam/MSStore, which update the app themselves).
#[derive(Debug, Clone, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export))]
#[serde(rename_all = "camelCase")]
pub struct InstallInfo {
    /// Cargo compilation profile the binary was built with (`debug` or `release`).
    pub build_profile: String,
    /// Running a local development build (`cfg!(dev)`: the Tauri dev server, not a packaged app).
    pub is_dev: bool,
    /// Packaging format of the files currently on disk.
    pub bundled_using: BundleType,
    /// Where the user obtained Seelen UI from.
    pub distributed_by: DistributionChannel,
    /// The WebView2 runtime is a fixed version bundled with the app instead of the one installed on
    /// the system.
    pub is_fixed_runtime: bool,
    /// Version of the WebView2 runtime in use (`"unknown"` if it could not be resolved).
    pub webview_version: String,
}

/// Packaging format Seelen UI was bundled as. This is the physical shape of the files on disk, not
/// where they came from (that is [`DistributionChannel`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export))]
pub enum BundleType {
    /// MSIX/APPX OS app package.
    Msix,
    /// NSIS setup installer.
    Nsis,
    /// Self-contained portable build, without an installer (also what the Steam depot ships).
    Portable,
}

/// Channel the user obtained Seelen UI from. Orthogonal to [`BundleType`]: e.g. Steam distributes a
/// [`BundleType::Portable`] build, and the Microsoft Store a [`BundleType::Msix`] one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export))]
pub enum DistributionChannel {
    /// Microsoft Store.
    MsStore,
    /// Steam store (build compiled with the `steam` feature, linking the Steamworks SDK).
    Steam,
    /// Distributed directly by us (GitHub releases: NSIS installer or portable zip).
    Portable,
}
