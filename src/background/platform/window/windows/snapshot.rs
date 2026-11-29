//! Serializable snapshots of a window, built from its Win32 data (umid, relaunch info, badges).

use crate::system_modules::start::StartMenuManager;
use seelen_core::system_state::{
    FocusedApp, Relaunch, RelaunchArguments, UserAppWindow, WindowAttention, WindowIdentity,
};

use crate::{
    utils::get_parts_of_inline_command, windows_api::types::AppUserModelId,
    windows_api::window_badges::WindowBadges, windows_api::wpn_service::WpnService,
};

use super::{super::Window, NativeWindow};

impl NativeWindow {
    /// `Relaunch` info and `prevent_pinning` both only apply to windows with a
    /// property-store assigned umid, so they're derived from it together.
    pub fn relaunch_info(&self, umid: &Option<AppUserModelId>) -> Option<(Relaunch, bool)> {
        let Some(AppUserModelId::PropertyStore(umid)) = umid else {
            return None;
        };

        // apps with a start menu shortcut are launched through `shell:AppsFolder\umid`, which
        // already applies the shortcut arguments and working dir
        if StartMenuManager::instance().has_shortcut_with_umid(umid) {
            return None;
        }

        let cmd = self.relaunch_command()?;
        let (command, args) = get_parts_of_inline_command(&cmd);

        let relaunch = Relaunch {
            command,
            args: args.map(RelaunchArguments::String),
            working_dir: None,
            icon: self.relaunch_icon(),
        };
        Some((relaunch, self.prevent_pinning()))
    }

    /// Same as [`Self::relaunch_info`] with `prevent_pinning` resolved for any window.
    pub fn relaunch_and_pinning(&self, umid: &Option<AppUserModelId>) -> (Option<Relaunch>, bool) {
        // consent.exe can't be relaunched, and has no icon: the relaunch only carries the shield
        // the native taskbar shows
        if self.is_elevation_prompt() {
            let relaunch = Relaunch {
                command: super::CONSENT_PATH.to_string_lossy().into_owned(),
                args: None,
                working_dir: None,
                icon: Some(super::UAC_SHIELD_ICON.clone()),
            };
            return (Some(relaunch), true);
        }
        let (relaunch, prevent_pinning) = self.relaunch_info(umid).unzip();
        (relaunch, prevent_pinning.unwrap_or(false))
    }

    pub fn snapshot(&self) -> UserAppWindow {
        let umid = self.app_user_model_id();
        let (relaunch, prevent_pinning) = self.relaunch_and_pinning(&umid);
        let badge = WindowBadges::instance().get(self.handle());
        let badge_value = umid
            .as_ref()
            .and_then(|umid| WpnService::instance().ok()?.get_badge_value(umid.as_str()));

        let id = Window::from(self.handle()).id();
        UserAppWindow {
            id,
            #[allow(deprecated)]
            hwnd: id,
            monitor: self.monitor().stable_id().unwrap_or_default(),
            title: self.title(),
            app_name: self.app_display_name().unwrap_or_default(),
            is_iconic: self.is_minimized(),
            is_zoomed: self.is_maximized(),
            is_fullscreen: self.is_fullscreen(),
            umid: umid.map(|umid| umid.to_string()),
            process: self.process().snapshot(),
            prevent_pinning,
            is_elevation_prompt: self.is_elevation_prompt(),
            relaunch,
            rect: self.inner_rect().ok(),
            last_foreground_at: 0,
            attention: WindowAttention::None,
            badge_icon_path: badge.as_ref().map(|b| b.icon_path.clone()),
            badge_updated_at: badge.map_or(0, |b| b.updated_at),
            badge_value,
        }
    }

    pub fn focused_app_snapshot(&self) -> FocusedApp {
        let process = self.process();

        let id = Window::from(self.handle()).id();
        let owner_id = self.owner().map_or(WindowIdentity::from_handle(0), |w| {
            Window::from(w.handle()).id()
        });

        FocusedApp {
            id,
            owner_id,
            #[allow(deprecated)]
            hwnd: id,
            #[allow(deprecated)]
            owner_hwnd: owner_id,
            monitor: self.monitor().stable_id().unwrap_or_default(),
            title: self.title(),
            class: self.class(),
            name: self
                .app_display_name()
                .unwrap_or(String::from("Error on App Name")),
            exe: process.exe_path().ok(),
            umid: self.app_user_model_id().map(|umid| umid.to_string()),
            is_maximized: self.is_maximized(),
            is_fullscreened: self.is_fullscreen(),
            rect: self.inner_rect().ok(),
        }
    }
}
