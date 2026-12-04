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

/// Creating the first WebView2 environment can take longer on a cold profile.
pub async fn check_for_webview_optimal_state() -> bool {
    const STARTUP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
    log::info!("Testing webview optimal state...");

    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(create_probe_window().map_err(|error| error.to_string()));
    });

    match tokio::time::timeout(STARTUP_TIMEOUT, rx).await {
        Ok(Ok(Ok(()))) => {
            log::info!("Webview optimal state confirmed.");
            true
        }
        Ok(Ok(Err(error))) => {
            log::error!("Webview startup probe failed: {error}");
            false
        }
        Ok(Err(_)) => {
            log::error!("Webview startup probe exited before reporting its result.");
            false
        }
        Err(_) => {
            log::error!("Webview startup probe timed out after {STARTUP_TIMEOUT:?}.");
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
    crate::widgets::webview::native_window(&window)?;
    window.destroy()?;
    Ok(())
}
