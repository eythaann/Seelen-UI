use std::{
    io::Write,
    path::{Path, PathBuf},
};

use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
};

use super::domain::{NativeNotification, NotificationSystem};
use crate::{error::Result, platform::info::is_running_as_appx, utils::constants::SEELEN_COMMON};

/// AUMID registered by the NSIS installer on the Start Menu shortcut (it matches the Tauri bundle
/// identifier). Used as the toast notifier id when the app runs unpackaged; the packaged (MSIX)
/// run already carries a package identity, so it uses the default notifier instead.
const UNPACKAGED_AUMID: &str = "com.seelen.seelen-ui";

pub struct WindowsNotifier;

impl NotificationSystem for WindowsNotifier {
    fn show(notification: &NativeNotification) -> Result<()> {
        let icon_path = write_icon(&notification.icon_svg)?;
        let xml = build_toast_xml(&notification.title, &notification.body, &icon_path);

        let doc = XmlDocument::new()?;
        doc.LoadXml(&xml.into())?;
        let toast = ToastNotification::CreateToastNotification(&doc)?;

        let notifier = if is_running_as_appx() {
            ToastNotificationManager::CreateToastNotifier()?
        } else {
            ToastNotificationManager::CreateToastNotifierWithId(&UNPACKAGED_AUMID.into())?
        };
        notifier.Show(&toast)?;
        Ok(())
    }
}

/// Writes the inline SVG to a temp file so the toast can reference it as an image source.
fn write_icon(icon_svg: &str) -> Result<PathBuf> {
    let dir = SEELEN_COMMON.app_temp_dir();
    std::fs::create_dir_all(dir)?;
    let path = dir.join("season-event-notification.svg");
    let mut file = std::fs::File::create(&path)?;
    file.write_all(icon_svg.as_bytes())?;
    Ok(path)
}

fn build_toast_xml(title: &str, body: &str, icon_path: &Path) -> String {
    format!(
        r#"<toast>
    <visual>
        <binding template="ToastGeneric">
            <image placement="appLogoOverride" src="{icon}"/>
            <text>{title}</text>
            <text>{body}</text>
        </binding>
    </visual>
</toast>"#,
        icon = xml_escape(&icon_path.to_string_lossy()),
        title = xml_escape(title),
        body = xml_escape(body),
    )
}

/// Minimal XML text/attribute escaping for the values interpolated into the toast document.
fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
