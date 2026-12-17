use seelen_core::state::UpdateChannel;
use slu_ipc::{IPC, ServiceIpc, messages::SvcAction};
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::{
    app::get_app_handle,
    error::Result,
    platform::info::{has_fixed_runtime, was_installed_using_nsis},
    state::FULL_STATE,
};

pub static SIGN_PUB_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDQ4QjU1RUI0NEM0NzBERUIKUldUckRVZE10RjYxU0lpaERvdklYL05DVlg0Sk9EVngvaEgzZjMvU1NNemJTZXZ1K0dNVXU3ZkQK";

pub async fn check_for_updates() -> Result<Option<Update>> {
    // Only the NSIS installer build self-updates through the Tauri updater: every other
    // distribution (MSIX via the Store, Steam, portable) updates by other means, and a fixed
    // WebView2 runtime can't be carried by the updater. `is_dev` is kept explicit for clarity
    // (a dev run is never an NSIS install anyway).
    if !was_installed_using_nsis() || has_fixed_runtime() {
        return Ok(None);
    }

    let state = FULL_STATE.load();
    let channel = state.settings.updater.channel;
    let mut update = None;

    if channel == UpdateChannel::Nightly {
        let updater: tauri_plugin_updater::Updater = get_app_handle()
            .updater_builder()
            .pubkey(SIGN_PUB_KEY)
            .endpoints(vec![
                "https://github.com/eythaann/Seelen-UI/releases/download/nightly/latest.json"
                    .try_into()
                    .expect("Failed to parse url"),
            ])?
            .build()?;
        update = updater.check().await?;
    }

    // Release Channel
    if update.is_none() {
        let updater: tauri_plugin_updater::Updater = get_app_handle()
            .updater_builder()
            .pubkey(SIGN_PUB_KEY)
            .endpoints(vec![
                "https://github.com/eythaann/Seelen-UI/releases/latest/download/latest.json"
                    .try_into()
                    .expect("Failed to parse url"),
            ])?
            .build()?;
        update = updater.check().await?;
    }

    Ok(update)
}

pub async fn trace_update_intallation(update: Update) -> Result<()> {
    log::trace!("Update: downloading");
    let bytes = update
        .download(
            |_chunk_length, _content_length| {},
            || log::trace!("Update: download finished"),
        )
        .await?;

    // Send Stop synchronously and wait for the service to actually exit before
    // handing off to the NSIS installer. Using fire-and-forget here means the
    // Tokio runtime can shut down before the IPC message is delivered, leaving
    // the service's app-monitoring loop alive to fight the installer.
    if let Err(err) = ServiceIpc::send(SvcAction::Stop).await {
        log::warn!("Failed to send stop to service before update: {err}");
    } else {
        // Poll until the service IPC is no longer reachable (process exited)
        // or we time out after ~2 s and let the NSIS PREINSTALL handle it.
        let mut waited_ms = 0u32;
        while ServiceIpc::can_stablish_connection() && waited_ms < 2000 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            waited_ms += 100;
        }
    }

    update.install(bytes)?;
    log::trace!("Update: intallation finished");
    Ok(())
}
