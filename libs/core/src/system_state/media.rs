use std::path::PathBuf;

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct MediaPlayerOwner {
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct MediaPlayerTimeline {
    /// The starting timestamp in nanoseconds (aparently it's always 0)
    pub start: i64,
    /// The total duration of the media item in nanoseconds
    pub end: i64,
    /// Current playback position in nanoseconds
    pub position: i64,
    /// The earliest timestamp at which the current media item can currently seek to. (in nanoseconds)
    pub min_seek: i64,
    /// The furthest timestamp at which the content can currently seek to. (in nanoseconds)
    pub max_seek: i64,
    pub last_updated_time: i64,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct MediaPlayer {
    pub umid: String,
    pub title: String,
    pub author: String,
    pub thumbnail: Option<PathBuf>,
    pub owner: MediaPlayerOwner,
    pub timeline: MediaPlayerTimeline,
    pub playing: bool,
    pub default: bool,
    pub controls: MediaPlayerControls,
}

#[derive(Debug, Default, Clone, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct MediaPlayerControls {
    pub previous: bool,
    pub toggle_play_pause: bool,
    pub next: bool,
    pub seek: bool,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct MediaDeviceSession {
    /// Windows session identifier. Not unique: the sessions of the processes of a same
    /// app usually share it (e.g. Discord).
    pub id: String,
    /// Unique per session.
    pub instance_id: String,
    /// The app owning the session: shared by all the sessions of a same app, even when
    /// their `id` differs. Volume and mute commands apply to every session of the app.
    pub app_id: String,
    pub process_id: u32,
    pub name: String,
    pub icon_path: Option<PathBuf>,
    pub is_system: bool,
    pub volume: f32,
    pub muted: bool,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(repr(enum = name)))]
pub enum MediaDeviceType {
    Input,
    Output,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct MediaDevice {
    pub id: String,
    pub name: String,
    pub r#type: MediaDeviceType,
    pub is_default_multimedia: bool,
    pub is_default_communications: bool,
    pub sessions: Vec<MediaDeviceSession>,
    pub volume: f32,
    pub muted: bool,
}

#[derive(Debug, Clone, Serialize)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AudioWaveform {
    /// Mono PCM samples from the ring buffer (2048 values), each in [-1.0, 1.0].
    pub samples: Vec<f32>,
    /// FFT magnitude bins (128 values) in dBFS. Typical range: [-120.0, 0.0].
    pub frequencies: Vec<f32>,
}
