//! Rebuilds the toast XML of a notification, as the listener only exposes its plain text.

use std::path::{Path, PathBuf};

use seelen_core::system_state::{Toast, ToastBindingChild, ToastText};
use tauri::Manager;
use windows::{
    ApplicationModel::AppInfo,
    Foundation::Uri,
    UI::Notifications::{KnownNotificationBindings, Notification, ToastNotification},
};
use windows_collections::IVectorView;

use crate::{
    app::get_app_handle, error::Result, utils::convert_file_to_src,
    windows_api::msix::get_hightest_quality_posible_for_uwp_image,
};

/// The toast of the app history matching the notification text, or one generated from the
/// plain text if none matches.
pub fn toast_content(
    notification: &Notification,
    toast_notifications: Option<IVectorView<ToastNotification>>,
    umid: &str,
) -> Result<Toast> {
    let visuals = notification.Visual()?;
    let binding = visuals.GetBinding(&KnownNotificationBindings::ToastGeneric()?)?;
    let text_sequence = binding.GetTextElements()?;

    let mut plain_texts = Vec::new();
    for text in text_sequence {
        plain_texts.push(normalize_toast_text(&text.Text()?.to_string_lossy()));
    }
    let notification_text = plain_texts.concat();

    if let Some(toast_notifications) = toast_notifications {
        for toast_notification in toast_notifications {
            // this can be null when the notification count is bigger than the max allowed by default 20
            let Ok(content) = toast_notification.Content() else {
                continue;
            };
            let Ok(toast_xml) = content.GetXml().map(|x| x.to_string()) else {
                continue;
            };
            let Ok(mut toast) = quick_xml::de::from_str::<Toast>(&toast_xml) else {
                continue;
            };
            if notification_text == text_for_comparison(&toast) {
                clean_toast(&mut toast, umid);
                return Ok(toast);
            }
        }
    }

    log::debug!("Toast content not found, generating one from plain text");
    let mut toast = fallback_toast_from_texts(plain_texts);
    clean_toast(&mut toast, umid);
    Ok(toast)
}

/// Resolves the image sources of the toast into files the webviews can load without failing the toast.
fn clean_toast(toast: &mut Toast, umid: &str) {
    let has_images = toast
        .visual
        .binding
        .children
        .iter()
        .any(|entry| matches!(entry, ToastBindingChild::Image(image) if !image.src.is_empty()));
    if !has_images {
        return;
    }

    let package_path = AppInfo::GetFromAppUserModelId(&umid.into())
        .and_then(|info| info.Package())
        .and_then(|package| package.InstalledPath())
        .map(|path| PathBuf::from(path.to_os_string()))
        .ok();

    for entry in &mut toast.visual.binding.children {
        let ToastBindingChild::Image(image) = entry else {
            continue;
        };

        if image.src.is_empty() {
            continue;
        }

        log::trace!("Resolving image src: \"{}\"", image.src);
        match resolve_image_src(&image.src, package_path.as_deref(), umid) {
            Ok(Some(resolved)) => image.src = resolved,
            Ok(None) => {}
            Err(err) => {
                log::debug!("Failed to resolve toast image src \"{}\": {err}", image.src);
                image.src.clear();
            }
        }
    }
}

fn resolve_image_src(src: &str, package_path: Option<&Path>, umid: &str) -> Result<Option<String>> {
    if is_raw_local_windows_path(src) {
        let path = Path::new(src);
        return Ok(Some(if path.exists() {
            convert_file_to_src(path)
        } else {
            String::new()
        }));
    }

    if is_unc_or_device_path(src) {
        log::debug!("Skipping UNC toast image src \"{src}\" to avoid blocking network lookup");
        return Ok(Some(String::new()));
    }

    let uri = Uri::CreateUri(&src.into())?;
    let scheme = uri.SchemeName()?.to_string_lossy();
    let uri_path_str = Uri::UnescapeComponent(&uri.Path()?)?
        .to_string_lossy()
        .trim_start_matches('/')
        .to_owned();
    let uri_path = PathBuf::from(&uri_path_str);

    // https://learn.microsoft.com/en-us/windows/uwp/app-resources/uri-schemes
    // https://learn.microsoft.com/en-us/uwp/schemas/tiles/toastschema/element-image
    match scheme.as_str() {
        "http" | "https" => Ok(None),
        "ms-appx" | "ms-appx-web" => {
            let Some(package_path) = package_path else {
                return Ok(Some(String::new()));
            };
            let path = package_path.join(uri_path);
            if let Some((path, _)) = get_hightest_quality_posible_for_uwp_image(&path) {
                log::debug!("  Resolved path: {}", path.display());
                Ok(Some(convert_file_to_src(&path)))
            } else {
                log::warn!("  Unable to resolve path {}", path.display());
                Ok(Some(String::new()))
            }
        }
        "ms-appdata" => {
            let parent = if uri_path.starts_with("local") {
                "LocalState"
            } else if uri_path.starts_with("roaming") {
                "LocalCache"
            } else {
                return Ok(None);
            };

            let uri_path = PathBuf::from(
                Uri::UnescapeComponent(&uri.Path()?)?
                    .to_string_lossy()
                    .to_lowercase()
                    .trim_start_matches('/')
                    .trim_start_matches("local/")
                    .trim_start_matches("roaming/"),
            );

            let package_family_name = AppInfo::GetFromAppUserModelId(&umid.into())?
                .PackageFamilyName()?
                .to_string_lossy();

            let path = get_app_handle()
                .path()
                .local_data_dir()?
                .join("Packages")
                .join(package_family_name)
                .join(parent)
                .join(uri_path);

            log::debug!("  Resolved path: {}", path.display());
            Ok(Some(convert_file_to_src(&path)))
        }
        "file" => Ok(Some(
            if !is_unc_or_device_path(&uri_path_str) && uri_path.exists() {
                convert_file_to_src(&uri_path)
            } else {
                // telegram desktop from ms store uses file intead of ms-appdata
                // so this causes the image to be missing, windows doesn't show image as well
                // so we decide to follow same behavior.
                String::new()
            },
        )),
        _ => Ok(None),
    }
}

fn is_raw_local_windows_path(src: &str) -> bool {
    if let Some(rest) = src.strip_prefix(r"\\?\") {
        let bytes = rest.as_bytes();
        return bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\';
    }
    let bytes = src.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
}

fn is_unc_or_device_path(src: &str) -> bool {
    !is_raw_local_windows_path(src) && (src.starts_with(r"\\") || src.starts_with("//"))
}

fn fallback_toast_from_texts(texts: impl IntoIterator<Item = String>) -> Toast {
    let mut toast = Toast::default();
    toast.visual.binding.children = texts
        .into_iter()
        .map(|content| ToastBindingChild::Text(ToastText { id: None, content }))
        .collect();
    toast
}

fn text_for_comparison(toast: &Toast) -> String {
    let mut text = String::new();
    // only the first two top-level text entries are exposed by UserNotification::Visual,
    // so only those are relevant for comparison
    for entry in toast
        .visual
        .binding
        .children
        .iter()
        .filter_map(|entry| match entry {
            ToastBindingChild::Text(entry) => Some(entry),
            _ => None,
        })
        .take(2)
    {
        text.push_str(&normalize_toast_text(&entry.content));
    }
    text
}

fn normalize_toast_text(text: &str) -> String {
    text.replace("\r\n", "\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use seelen_core::system_state::{
        Toast, ToastBindingChild, ToastGroup, ToastImage, ToastSubGroup, ToastSubGroupChild,
        ToastText,
    };

    use super::{
        fallback_toast_from_texts, is_raw_local_windows_path, is_unc_or_device_path,
        resolve_image_src, text_for_comparison,
    };

    #[test]
    fn recognizes_raw_local_windows_paths_only() {
        assert!(is_raw_local_windows_path(r"C:\Users\alice\avatar.png"));
        assert!(is_raw_local_windows_path("D:/cache/avatar.png"));
        assert!(is_raw_local_windows_path(r"\\?\C:\Users\alice\avatar.png"));

        assert!(!is_raw_local_windows_path(r"\\server\share\icon.png"));
        assert!(!is_raw_local_windows_path(r"\\?\UNC\server\share\icon.png"));
        assert!(!is_raw_local_windows_path("//server/share/icon.png"));
        assert!(!is_raw_local_windows_path(
            "file:///C:/Users/alice/avatar.png"
        ));
        assert!(!is_raw_local_windows_path("https://example.com/a.png"));
        assert!(!is_raw_local_windows_path("http://asset.localhost/a.png"));
        assert!(!is_raw_local_windows_path("ms-appx:///Assets/Logo.png"));
        assert!(!is_raw_local_windows_path("relative/avatar.png"));
        assert!(!is_raw_local_windows_path("C:relative.png"));
        assert!(!is_raw_local_windows_path("1:/invalid.png"));
        assert!(!is_raw_local_windows_path(""));
    }

    #[test]
    fn clears_unc_image_sources_without_probing_network() {
        for unc in [
            r"\\nonexistent.invalid\share\icon.png",
            r"\\?\UNC\nonexistent.invalid\share\icon.png",
            "//nonexistent.invalid/share/icon.png",
        ] {
            assert!(is_unc_or_device_path(unc));
            assert_eq!(
                resolve_image_src(unc, None, "").unwrap(),
                Some(String::new())
            );
        }

        assert!(!is_unc_or_device_path(r"C:\Users\alice\avatar.png"));
        assert!(!is_unc_or_device_path(r"\\?\C:\Users\alice\avatar.png"));
        assert!(!is_unc_or_device_path("https://example.com/a.png"));
    }

    #[test]
    fn text_for_comparison_uses_first_two_normalized_top_level_texts() {
        let mut toast = Toast::default();
        toast.visual.binding.children = vec![
            ToastBindingChild::Image(ToastImage {
                id: Some(1),
                src: "C:\\icon.png".to_owned(),
                alt: None,
                add_image_query: false,
                placement: None,
                hint_crop: None,
            }),
            ToastBindingChild::Text(ToastText {
                id: Some(1),
                content: "  Title\r\n".to_owned(),
            }),
            ToastBindingChild::Group(ToastGroup {
                subgroup: vec![ToastSubGroup {
                    children: vec![ToastSubGroupChild::Text(ToastText {
                        id: None,
                        content: "Grouped".to_owned(),
                    })],
                }],
            }),
            ToastBindingChild::Text(ToastText {
                id: Some(2),
                content: "Line 1\r\nLine 2  ".to_owned(),
            }),
            ToastBindingChild::Text(ToastText {
                id: Some(3),
                content: "Third text".to_owned(),
            }),
        ];

        assert_eq!(text_for_comparison(&toast), "TitleLine 1\nLine 2");
    }

    #[test]
    fn fallback_toast_preserves_plain_text_entries() {
        let toast =
            fallback_toast_from_texts(["Title".to_owned(), "Body line 1\nBody line 2".to_owned()]);

        assert_eq!(toast.visual.binding.children.len(), 2);
        assert_eq!(text_for_comparison(&toast), "TitleBody line 1\nBody line 2");
    }

    #[test]
    fn parses_toast_xml_and_rejects_malformed_xml() {
        let xml = r#"<toast><visual><binding template="ToastGeneric"><text>Hello</text><text>World</text></binding></visual></toast>"#;
        let toast: Toast = quick_xml::de::from_str(xml).unwrap();
        assert_eq!(text_for_comparison(&toast), "HelloWorld");

        assert!(quick_xml::de::from_str::<Toast>("<toast><broken>").is_err());
    }
}
