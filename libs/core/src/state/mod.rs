pub mod settings;
mod toolbar_items;
mod weg_items;
mod wm_layout;
mod workspaces;

pub use settings::*;
pub use toolbar_items::*;
pub use weg_items::*;
pub use wm_layout::*;
pub use workspaces::*;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsBackup {
    pub data: serde_json::Value,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}
