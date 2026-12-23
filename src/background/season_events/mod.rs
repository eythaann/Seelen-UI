//! Seasonal events (e.g. Christmas).
//!
//! On the day of a bundled event, and only while [`Settings::season_events`] is enabled, the
//! event's theme and wallpaper take over as the *only* active ones. The user's usual
//! configuration (active themes + every wallpaper-collection assignment) is captured into a
//! restore point on disk before the takeover, and put back once the day is over (or the feature
//! is disabled), so the override never permanently mutates the user's settings.
//!
//! Reconciliation is serialized through a single background task (fed by a channel) instead of a
//! shared lock, so it never holds a guard across an `.await` and can't race with itself.

mod notification;

use std::{
    path::PathBuf,
    sync::{LazyLock, OnceLock},
    time::Duration,
};

use arc_swap::ArcSwap;
use chrono::{Datelike, Local, Timelike};
use seelen_core::{
    handlers::SeelenEvent,
    resource::{AssetsTable, Event, SluResource, ThemeId, WallpaperCollection},
    state::WorkspaceId,
    system_state::MonitorId,
};
use serde::{Deserialize, Serialize};
use slu_ipc::commands::EventCommand;
use tokio::sync::mpsc;
use uuid::Uuid;

use crate::{
    app::emit_to_webviews,
    error::{Result, ResultLogExt},
    get_tokio_handle,
    resources::RESOURCES,
    state::{FULL_STATE, StateEvent, StateManager},
    utils::constants::SEELEN_COMMON,
};

/// The event currently taking over the theme/wallpaper, exposed to the UI so it can lock the
/// theme/wallpaper selectors while a takeover is active.
static RUNNING_EVENT: LazyLock<ArcSwap<Option<Event>>> =
    LazyLock::new(|| ArcSwap::from_pointee(None));

impl crate::tauri_handlers::Handlers {
    pub fn get_running_season_event() -> Option<Event> {
        RUNNING_EVENT.load().as_ref().clone()
    }
}

/// Stores the running event and notifies the webviews.
fn set_running_event(event: Option<Event>) {
    emit_to_webviews(SeelenEvent::StateRunningSeasonEventChanged, event.clone());
    RUNNING_EVENT.store(std::sync::Arc::new(event));
}

/// Fixed name of the synthetic wallpaper collection used during a takeover.
const SEASON_COLLECTION_NAME: &str = "Season Event";
/// Never wait longer than this between reconciliations, so a machine that was asleep across
/// midnight still catches up shortly after waking.
const MAX_CHECK_INTERVAL_SECS: i64 = 3600;

static RECONCILE_TX: OnceLock<mpsc::UnboundedSender<()>> = OnceLock::new();

/// The bundled events, loaded once at startup. Shared so the CLI handler can validate names.
static EVENTS: OnceLock<Vec<LoadedEvent>> = OnceLock::new();

/// Event key forced active (`slu event set <name>`), ignoring the date and the `season_events`
/// toggle. In-memory only, so restarting Seelen UI returns to the normal date-based behavior.
static FORCED_EVENT: LazyLock<ArcSwap<Option<String>>> =
    LazyLock::new(|| ArcSwap::from_pointee(None));

/// A bundled event together with the folder name it was loaded from (its stable key).
struct LoadedEvent {
    key: String,
    event: Event,
}

/// Loads the bundled events, applies the current state once, and keeps it in sync afterwards.
pub async fn initialize() {
    let events = load_bundled_events().await;
    if events.is_empty() {
        log::trace!("No bundled season events found");
    }
    EVENTS.set(events).ok();

    let (tx, rx) = mpsc::unbounded_channel();
    RECONCILE_TX.set(tx).ok();

    // Any settings change may toggle `season_events`, so re-evaluate on each one.
    StateManager::subscribe(|event| {
        if matches!(event, StateEvent::SettingsChanged { .. }) {
            request_reconcile();
        }
    });

    get_tokio_handle().spawn(reconcile_loop(rx));
}

/// Requests a reconciliation; no-op before [`initialize`] has run.
pub fn request_reconcile() {
    if let Some(tx) = RECONCILE_TX.get() {
        tx.send(()).ok();
    }
}

fn loaded_events() -> &'static [LoadedEvent] {
    EVENTS.get().map(Vec::as_slice).unwrap_or(&[])
}

/// Handles `slu event ...`: force, clear, or list seasonal events.
///
/// Returns `Some(text)` only for `list` (output to print on the client).
pub fn process_cli(command: EventCommand) -> Result<Option<String>> {
    match command {
        EventCommand::Set { name } => {
            if !loaded_events().iter().any(|e| e.key == name) {
                let available: Vec<&str> = loaded_events().iter().map(|e| e.key.as_str()).collect();
                return Err(
                    format!("Unknown season event '{name}'. Available: {available:?}").into(),
                );
            }
            FORCED_EVENT.store(std::sync::Arc::new(Some(name.clone())));
            request_reconcile();
            log::info!("Forcing season event '{name}'");
            Ok(None)
        }
        EventCommand::Clear => {
            FORCED_EVENT.store(std::sync::Arc::new(None));
            request_reconcile();
            log::info!("Cleared forced season event");
            Ok(None)
        }
        EventCommand::List => {
            let events = loaded_events();
            if events.is_empty() {
                return Ok(Some("No season events found.".to_string()));
            }
            let forced = FORCED_EVENT.load().as_ref().clone();
            let running = RUNNING_EVENT.load().is_some();
            let lines: Vec<String> = events
                .iter()
                .map(|e| {
                    let mut line = format!("{} ({:02}/{:02})", e.key, e.event.day, e.event.month);
                    if forced.as_deref() == Some(e.key.as_str()) {
                        line.push_str(if running {
                            " [forced, active]"
                        } else {
                            " [forced]"
                        });
                    }
                    line
                })
                .collect();
            Ok(Some(lines.join("\n")))
        }
    }
}

/// Owns the applied-event state and processes reconciliation requests one at a time.
async fn reconcile_loop(mut rx: mpsc::UnboundedReceiver<()>) {
    // Restore point on disk means an event takeover was already active in a previous run.
    let mut applied: Option<String> = read_restore_point().map(|rp| rp.event_key);

    loop {
        reconcile(loaded_events(), &mut applied).await.log_error();

        tokio::select! {
            _ = tokio::time::sleep(duration_until_next_check()) => {}
            recv = rx.recv() => {
                if recv.is_none() {
                    break; // all senders dropped (never happens in practice)
                }
            }
        }
    }
}

/// Brings the live state in line with "what should be active right now".
async fn reconcile(events: &[LoadedEvent], applied: &mut Option<String>) -> Result<()> {
    // A forced event (`slu event set`) wins over the date and the `season_events` toggle.
    let forced = FORCED_EVENT.load().as_ref().clone();
    let desired = if let Some(key) = forced {
        events.iter().any(|e| e.key == key).then_some(key)
    } else if FULL_STATE.load().settings.season_events {
        today_event_key(events)
    } else {
        None
    };

    if *applied == desired {
        // Steady state. On a fresh start the overlay is already persisted but the event's
        // embedded theme/wallpaper aren't in the catalog yet, so make sure they are, and that
        // the UI knows which event is running.
        if let Some(key) = applied.as_deref()
            && let Some(loaded) = events.iter().find(|e| e.key == key)
        {
            register_event_resources(&loaded.event).await;
            if RUNNING_EVENT.load().is_none() {
                set_running_event(Some(loaded.event.clone()));
            }
        }
        return Ok(());
    }

    // Leaving the previously applied event: restore the user's configuration first.
    if let Some(prev_key) = applied.as_deref() {
        restore_overlay().await.log_error();
        set_running_event(None);
        if let Some(loaded) = events.iter().find(|e| e.key == prev_key) {
            unregister_event_resources(&loaded.event).await;
        }
    }

    // Entering a new event: register its resources, then apply the takeover.
    if let Some(key) = &desired
        && let Some(loaded) = events.iter().find(|e| &e.key == key)
    {
        register_event_resources(&loaded.event).await;
        apply_overlay(&loaded.key, &loaded.event).await.log_error();
        set_running_event(Some(loaded.event.clone()));
        notify_event(&loaded.event);
    }

    *applied = desired;
    Ok(())
}

/// Returns the key of the event whose day/month matches today, if any.
fn today_event_key(events: &[LoadedEvent]) -> Option<String> {
    let now = Local::now();
    let (day, month) = (now.day() as u8, now.month() as u8);
    events
        .iter()
        .find(|e| e.event.day == day && e.event.month == month)
        .map(|e| e.key.clone())
}

/// Shows a native system notification announcing the event, localized to the user's language.
fn notify_event(event: &Event) {
    let title;
    let body;
    {
        let state = FULL_STATE.load();
        let lang = state.locale();
        title = event.title.get(lang).to_string();
        body = event.message.get(lang).to_string();
    }

    notification::NativeNotification {
        title,
        body,
        icon_svg: event.icon_svg.clone(),
    }
    .show()
    .log_error();
}

// ======================= resource (un)registration =======================

/// Adds the event's embedded theme/wallpaper to the live catalog so widgets can render them.
async fn register_event_resources(event: &Event) {
    let mut theme_added = false;
    if let Some(theme) = &event.theme
        && !RESOURCES.themes.contains_sync(&theme.id)
    {
        RESOURCES
            .themes
            .upsert_async(theme.id.clone(), std::sync::Arc::new(theme.clone()))
            .await;
        theme_added = true;
    }
    if theme_added {
        RESOURCES.emit_themes();
    }

    let mut wallpaper_added = false;
    if let Some(wallpaper) = &event.wallpaper
        && !RESOURCES.wallpapers.contains_sync(&wallpaper.id)
    {
        RESOURCES
            .wallpapers
            .upsert_async(wallpaper.id.clone(), std::sync::Arc::new(wallpaper.clone()))
            .await;
        wallpaper_added = true;
    }
    if wallpaper_added {
        RESOURCES.emit_wallpapers();
    }
}

/// Removes the event's embedded theme/wallpaper from the live catalog.
async fn unregister_event_resources(event: &Event) {
    if let Some(theme) = &event.theme {
        RESOURCES.themes.remove_async(&theme.id).await;
        RESOURCES.emit_themes();
    }
    if let Some(wallpaper) = &event.wallpaper {
        RESOURCES.wallpapers.remove_async(&wallpaper.id).await;
        RESOURCES.emit_wallpapers();
    }
}

// ============================ overlay apply/restore ============================

/// A snapshot of every field the takeover overwrites, so it can be reverted later.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct RestorePoint {
    event_key: String,
    active_themes: Vec<ThemeId>,
    default_collection: Option<Uuid>,
    /// `(monitor_id, collection_id)` for monitors that had a wallpaper collection assigned.
    monitor_collections: Vec<(MonitorId, Uuid)>,
    /// `(monitor_id, workspace_id, collection_id)` for workspaces that had one assigned.
    workspace_collections: Vec<(MonitorId, WorkspaceId, Uuid)>,
    /// Id of the synthetic collection added for the event wallpaper.
    synthetic_collection_id: Uuid,
}

/// Captures the current configuration and overrides the active theme/wallpaper with the event's.
async fn apply_overlay(key: &str, event: &Event) -> Result<()> {
    let theme_id = event.theme.as_ref().map(|t| t.id.clone());
    let wallpaper_id = event.wallpaper.as_ref().map(|w| w.id.clone());

    // Capture the restore point from the current (user) settings before touching anything.
    let synthetic_collection_id = Uuid::new_v4();
    let restore_point = {
        let state = FULL_STATE.load();
        let settings = &state.settings;

        let mut monitor_collections = Vec::new();
        let mut workspace_collections = Vec::new();
        for (monitor_id, monitor) in &settings.monitors_v3 {
            if let Some(collection_id) = monitor.wallpaper_collection {
                monitor_collections.push((monitor_id.clone(), collection_id));
            }
            for (workspace_id, workspace) in &monitor.by_workspace {
                if let Some(collection_id) = workspace.wallpaper_collection {
                    workspace_collections.push((
                        monitor_id.clone(),
                        workspace_id.clone(),
                        collection_id,
                    ));
                }
            }
        }

        RestorePoint {
            event_key: key.to_string(),
            active_themes: settings.active_themes.clone(),
            default_collection: settings.by_widget.wall.default_collection,
            monitor_collections,
            workspace_collections,
            synthetic_collection_id,
        }
    };

    write_restore_point(&restore_point).await?;

    FULL_STATE.rcu(move |state| {
        let mut state = state.cloned();
        let settings = &mut state.settings;

        if let Some(theme_id) = &theme_id {
            // the base theme must always stay enabled; the event theme sits on top of it
            settings.active_themes = vec!["@default/theme".into(), theme_id.clone()];
        }

        if let Some(wallpaper_id) = &wallpaper_id {
            // event wallpaper becomes the one and only, everywhere
            settings
                .wallpaper_collections
                .retain(|c| c.id != synthetic_collection_id);
            settings.wallpaper_collections.push(WallpaperCollection {
                id: synthetic_collection_id,
                name: SEASON_COLLECTION_NAME.to_string(),
                wallpapers: vec![wallpaper_id.clone()],
                hidden: true,
            });
            settings.by_widget.wall.default_collection = Some(synthetic_collection_id);
            for monitor in settings.monitors_v3.values_mut() {
                monitor.wallpaper_collection = None;
                for workspace in monitor.by_workspace.values_mut() {
                    workspace.wallpaper_collection = None;
                }
            }
        }

        state
    });

    FULL_STATE.load().write_settings()?;
    log::info!("Season event '{key}' applied");
    Ok(())
}

/// Reverts the takeover using the stored restore point, then discards it.
async fn restore_overlay() -> Result<()> {
    let Some(restore_point) = read_restore_point() else {
        return Ok(());
    };

    FULL_STATE.rcu(move |state| {
        let mut state = state.cloned();
        let settings = &mut state.settings;

        settings.active_themes = restore_point.active_themes.clone();
        settings.by_widget.wall.default_collection = restore_point.default_collection;
        settings
            .wallpaper_collections
            .retain(|c| c.id != restore_point.synthetic_collection_id);

        for (monitor_id, collection_id) in &restore_point.monitor_collections {
            if let Some(monitor) = settings.monitors_v3.get_mut(monitor_id) {
                monitor.wallpaper_collection = Some(*collection_id);
            }
        }
        for (monitor_id, workspace_id, collection_id) in &restore_point.workspace_collections {
            if let Some(monitor) = settings.monitors_v3.get_mut(monitor_id)
                && let Some(workspace) = monitor.by_workspace.get_mut(workspace_id)
            {
                workspace.wallpaper_collection = Some(*collection_id);
            }
        }

        state
    });

    FULL_STATE.load().write_settings()?;
    remove_restore_point().await;
    log::info!("Season event takeover reverted");
    Ok(())
}

// ================================ persistence ================================

fn restore_point_path() -> PathBuf {
    SEELEN_COMMON
        .app_data_dir()
        .join(".season_event_restore.json")
}

fn read_restore_point() -> Option<RestorePoint> {
    let path = restore_point_path();
    if !path.exists() {
        return None;
    }
    match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(rp) => Some(rp),
            Err(err) => {
                log::error!("Failed to parse season event restore point: {err}");
                None
            }
        },
        Err(err) => {
            log::error!("Failed to read season event restore point: {err}");
            None
        }
    }
}

async fn write_restore_point(restore_point: &RestorePoint) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(restore_point)?;
    tokio::fs::write(restore_point_path(), bytes).await?;
    Ok(())
}

async fn remove_restore_point() {
    tokio::fs::remove_file(restore_point_path()).await.ok();
}

// ================================= loading / timing =================================

async fn load_bundled_events() -> Vec<LoadedEvent> {
    let dir = SEELEN_COMMON.bundled_events_path().to_path_buf();
    let mut loaded = Vec::new();

    let mut entries = match tokio::fs::read_dir(&dir).await {
        Ok(entries) => entries,
        Err(_) => return loaded, // directory may not exist on some installs
    };

    while let Ok(Some(entry)) = entries.next_entry().await {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(key) = path.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
        match Event::load(&path).await {
            Ok(mut event) => {
                attach_embedded_assets(&mut event, &path).await;
                loaded.push(LoadedEvent { key, event });
            }
            Err(err) => log::error!("Failed to load season event '{key}': {err}"),
        }
    }

    loaded
}

/// Populates the embedded theme/wallpaper `assets` tables from their `assets/` subfolders.
///
/// `!extend` parses the nested resource's `metadata.yml` but does not run the folder-based asset
/// discovery that [`SluResource::load`] does for stand-alone resources, so we do it here (each file
/// in `<event>/theme/assets` becomes a `--theme-asset--<file-name>` css variable, and likewise for
/// the wallpaper).
async fn attach_embedded_assets(event: &mut Event, event_dir: &std::path::Path) {
    if let Some(theme) = event.theme.as_mut() {
        let dir = event_dir.join("theme").join("assets");
        if dir.is_dir()
            && let Ok(table) = AssetsTable::from_folder(&dir).await
        {
            *theme.assets_mut() = table;
        }
    }

    if let Some(wallpaper) = event.wallpaper.as_mut() {
        let dir = event_dir.join("wallpaper").join("assets");
        if dir.is_dir()
            && let Ok(table) = AssetsTable::from_folder(&dir).await
        {
            *wallpaper.assets_mut() = table;
        }
    }
}

/// Time until the next local midnight (plus a small buffer), capped so we never sleep too long.
fn duration_until_next_check() -> Duration {
    let now = Local::now();
    let seconds_since_midnight = now.num_seconds_from_midnight() as i64;
    let seconds_until_midnight = (86_400 - seconds_since_midnight) + 5;
    let seconds = seconds_until_midnight.clamp(1, MAX_CHECK_INTERVAL_SECS);
    Duration::from_secs(seconds as u64)
}
