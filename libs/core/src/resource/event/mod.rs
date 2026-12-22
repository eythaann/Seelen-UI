use std::path::Path;

use crate::{
    error::Result,
    resource::{ResourceText, Theme, Wallpaper, deserialize_extended_yaml_no_vars},
    utils::search_resource_entrypoint,
};

/// A calendar event (e.g. a holiday) that bundles a festive look for Seelen UI.
///
/// Events are loaded from a folder with a `metadata.yml` entrypoint. The
/// extended-YAML processor resolves the nested resources, so the document
/// typically references its parts with the custom tags:
///
/// ```yaml
/// title: Christmas
/// message: Merry Christmas!
/// day: 25
/// month: 12
/// iconSvg: !include ./icon.svg   # inlined as a string
/// theme: !extend ./theme         # parsed into a full Theme
/// wallpaper: !extend ./wallpaper # parsed into a full Wallpaper
/// ```
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), ts(export))]
#[serde(default, rename_all = "camelCase")]
pub struct Event {
    /// Short title of the event, shown as the heading.
    pub title: ResourceText,
    /// Message/greeting displayed to the user when the event is active.
    pub message: ResourceText,
    /// Day of the month the event happens on (1-31).
    pub day: u8,
    /// Month the event happens on (1-12).
    pub month: u8,
    /// Inline SVG markup for the event icon (usually loaded with `!include`).
    pub icon_svg: String,
    /// Optional theme applied while the event is active.
    pub theme: Option<Theme>,
    /// Optional wallpaper applied while the event is active.
    pub wallpaper: Option<Wallpaper>,
}

impl Event {
    /// Loads an event from a file or from a folder containing a `metadata.yml`
    /// entrypoint. The extended-YAML processor resolves `!include` / `!extend`
    /// tags relative to the document being read.
    pub async fn load(path: &Path) -> Result<Self> {
        let fs_meta = tokio::fs::metadata(path).await?;
        let file = if fs_meta.is_dir() {
            search_resource_entrypoint(path)
                .await
                .ok_or("No metadata file found")?
        } else {
            path.to_path_buf()
        };
        // Events have no `${self.id}` placeholders, so the no-vars processor is
        // enough and avoids requiring a top-level `id` on the document.
        let event: Self = deserialize_extended_yaml_no_vars(&file).await?;
        Ok(event)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::{error::Result, resource::Event};

    #[tokio::test]
    async fn loads_bundled_christmas_event() -> Result<()> {
        let path = PathBuf::from("../../src/static/events/christmas");
        let event = Event::load(&path).await?;

        assert_eq!(event.day, 25);
        assert_eq!(event.month, 12);
        assert_eq!(event.title.get("en"), "Christmas");
        assert!(!event.message.get("en").is_empty());

        // `!include` inlined the raw svg markup
        assert!(event.icon_svg.contains("<svg"));

        // `!extend` parsed the nested resources in full
        let theme = event.theme.expect("theme should be embedded");
        assert_eq!(theme.id.to_string(), "@seelen/christmas");
        // the scss `!include`s were compiled to css by the yaml processor
        assert!(theme.shared_styles.is_some());

        let wallpaper = event.wallpaper.expect("wallpaper should be embedded");
        assert_eq!(wallpaper.id.to_string(), "@seelen/christmas-snow");
        assert!(wallpaper.html.is_some());
        assert!(wallpaper.css.is_some());

        Ok(())
    }
}
