use base64::Engine;
use tauri::webview_version;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::{app::get_app_handle, error::Result};

use super::IntegrityError;

pub fn validate_webview_runtime() -> std::result::Result<(), IntegrityError> {
    match webview_version() {
        Ok(version) => {
            let major: u32 = version
                .split('.')
                .next()
                .unwrap_or("0")
                .parse()
                .unwrap_or(0);
            if major < 110 {
                Err(IntegrityError::WebviewRuntimeOutdated)
            } else {
                Ok(())
            }
        }
        Err(_) => Err(IntegrityError::WebviewRuntimeNotInstalled),
    }
}

pub fn show_not_installed_dialog(app: &tauri::AppHandle) -> Result<()> {
    let ok_pressed = app
        .dialog()
        .message(t!("runtime.not_found_description"))
        .title(t!("runtime.not_found"))
        .kind(MessageDialogKind::Error)
        .buttons(MessageDialogButtons::OkCustom(
            t!("runtime.download").to_string(),
        ))
        .blocking_show();
    if ok_pressed {
        open_webview2_download()?;
    }
    Ok(())
}

pub fn show_outdated_dialog(app: &tauri::AppHandle) -> Result<()> {
    let ok_pressed = app
        .dialog()
        .message(t!("runtime.outdated_description", min_version = "110"))
        .title(t!("runtime.outdated"))
        .kind(MessageDialogKind::Error)
        .buttons(MessageDialogButtons::OkCustom(
            t!("runtime.download").to_string(),
        ))
        .blocking_show();
    if ok_pressed {
        open_webview2_download()?;
    }
    Ok(())
}

fn open_webview2_download() -> Result<()> {
    let url = "https://developer.microsoft.com/en-us/microsoft-edge/webview2/?form=MA13LH#download";
    crate::platform::shell::open(url)
}

/// Try creating a webview window, tauri for some reason could panic stopping the setup hook and for some reason
/// the panic hook is not catching this so this implementation is a workaround for that.
pub async fn check_for_webview_optimal_state() -> bool {
    // The first WebView2 environment of a cold profile can take several seconds to be created.
    const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
    log::info!("Testing webview optimal state...");

    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(create_probe_window().map_err(|err| err.to_string()));
    });

    match tokio::time::timeout(TIMEOUT, rx).await {
        Ok(Ok(Ok(()))) => {
            log::info!("Webview optimal state confirmed.");
            true
        }
        Ok(Ok(Err(err))) => {
            log::error!("Webview optimal state check failed: {err}");
            false
        }
        // the sender was dropped: the probe thread panicked
        Ok(Err(_)) => {
            log::error!("Webview optimal state check panicked.");
            false
        }
        Err(_) => {
            log::error!("Webview optimal state check timed out after {TIMEOUT:?}.");
            false
        }
    }
}

fn create_probe_window() -> Result<()> {
    let label = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode("@seelen/integrity");
    let window = tauri::WebviewWindowBuilder::new(
        get_app_handle(),
        &label,
        tauri::WebviewUrl::App("vanilla/integrity/index.html".into()),
    )
    .visible(false)
    .build()?;
    crate::widgets::webview::native_window(&window)?; // build could not fail so we check for the handle.
    window.destroy()?; // close the fake window
    Ok(())
}
