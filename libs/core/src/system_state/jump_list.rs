use std::path::PathBuf;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export, optional_fields = nullable))]
pub struct AppJumpList {
    #[serde(default)]
    pub categories: Vec<JumpListCategory>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export, optional_fields = nullable))]
pub struct JumpListCategory {
    pub kind: JumpListCategoryKind,
    /// Only set for `Custom` categories.
    pub title: Option<String>,
    #[serde(default)]
    pub items: Vec<JumpListEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export, repr(enum = name)))]
pub enum JumpListCategoryKind {
    Pinned,
    Recent,
    Frequent,
    Tasks,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export, optional_fields = nullable))]
pub struct JumpListEntry {
    pub id: String,
    pub title: String,
    pub description: Option<String>,
    pub target_path: Option<String>,
    pub arguments: Option<String>,
    pub working_dir: Option<String>,
    pub icon_path: Option<PathBuf>,
    pub source: JumpListEntrySource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all_fields = "camelCase")]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export, optional_fields = nullable))]
pub enum JumpListEntrySource {
    /// Pinned/Recent/Frequent entries managed by Windows; the user can remove them.
    Automatic { app_id: String, stream_name: String },
    /// Entries declared by the app itself (Tasks and custom categories).
    Custom { app_id: String },
}
