use clap::Parser;
use slu_ipc::{
    AppIpc,
    commands::{AppCli, AppCommand},
    messages::{AppMessage, IpcResponse},
};

use crate::{
    cli::{process_app_command, uri::process_uri},
    error::{Result, ResultLogExt},
    system_modules::system_tray::SystemTrayManager,
};

#[cfg(windows)]
use crate::windows_api::window_badges::WindowBadges;

pub struct SelfPipe;
impl SelfPipe {
    async fn handle_raw_cli_message(argv: Vec<String>) -> Result<Option<String>> {
        if argv.is_empty() {
            return Ok(None);
        }

        // Normalize argv: always use a fixed program name as argv[0] for clap.
        // The first element may be an executable path (seelen-ui.exe, slu.exe, etc.)
        // or already a subcommand when called internally.
        let normalized: Vec<String> =
            if argv[0].ends_with(".exe") || argv[0].contains('\\') || argv[0].contains('/') {
                std::iter::once("seelen-ui.exe".to_string())
                    .chain(argv.into_iter().skip(1))
                    .collect()
            } else {
                std::iter::once("seelen-ui.exe".to_string())
                    .chain(argv)
                    .collect()
            };

        if let Ok(cli) = AppCli::try_parse_from(normalized) {
            return process_app_command(cli.command)
                .await
                .inspect_err(|err| log::error!("Failed to process command: {err}"));
        }
        Ok(None)
    }

    async fn handle_message(message: AppMessage) -> IpcResponse {
        match message {
            AppMessage::Cli(argv) => match Self::handle_raw_cli_message(argv).await {
                Ok(Some(output)) => return IpcResponse::Data(output),
                Ok(None) => {}
                Err(err) => return IpcResponse::Err(err.to_string()),
            },
            AppMessage::Command(cmd) => match process_app_command(cmd).await {
                Ok(Some(output)) => return IpcResponse::Data(output),
                Ok(None) => {}
                Err(err) => {
                    log::error!("Failed to process command: {err}");
                    return IpcResponse::Err(err.to_string());
                }
            },
            AppMessage::OpenUri(uri) => {
                tokio::spawn(async move {
                    process_uri(&uri).await.log_error();
                });
            }
            AppMessage::TrayChanged(event) => {
                SystemTrayManager::handle_tray_event(event);
            }
            // sent by the hook injected in explorer (`ITaskbarList3` calls), Windows only
            #[cfg(windows)]
            AppMessage::TaskbarButtonChanged(event) => {
                WindowBadges::instance().process_event(event);
            }
            AppMessage::Debug(_msg) => {}
        }

        IpcResponse::Success
    }

    pub fn start_listener() -> Result<()> {
        AppIpc::start(Self::handle_message)?;
        Ok(())
    }

    pub async fn request_open_settings() -> Result<()> {
        AppIpc::send(AppMessage::Command(AppCommand::Settings)).await?;
        Ok(())
    }
}
