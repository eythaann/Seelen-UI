use std::{
    borrow::Cow,
    collections::HashMap,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use url::Url;

use crate::{error::Result, resource::ResourceDownloader};

type AssetKey = String;

#[derive(Debug, Default, Clone, Serialize, Deserialize, JsonSchema)]
#[cfg_attr(feature = "salvo", derive(salvo::oapi::ToSchema))]
#[cfg_attr(all(feature = "gen-binds", not(feature = "salvo")), derive(ts_rs::TS))]
pub struct AssetsTable(HashMap<AssetKey, AssetLocation>);

impl AssetsTable {
    /// Builds a table from the files inside `folder`: each file name (with extension) becomes a key
    /// and its full path the local asset location. Subfolders are ignored.
    pub async fn from_folder(folder: &Path) -> Result<Self> {
        let mut table = HashMap::new();
        let mut entries = tokio::fs::read_dir(folder).await?;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            if path.is_file() {
                let key = entry.file_name().to_string_lossy().into_owned();
                table.insert(key, AssetLocation::Local(path));
            }
        }
        Ok(Self(table))
    }

    /// Downloads every remote asset into `to` and returns a table pointing to the local copies.
    #[allow(clippy::wrong_self_convention)]
    pub async fn to_local(self, downloader: &impl ResourceDownloader, to: &Path) -> Result<Self> {
        let mut cached = HashMap::new();
        for (k, v) in self.0 {
            cached.insert(k, v.to_local(downloader, to).await?);
        }
        Ok(Self(cached))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(into = "String", from = "String")]
#[cfg_attr(
    all(feature = "gen-binds", not(feature = "salvo")),
    derive(ts_rs::TS),
    ts(type = "string & { __brand: 'AssetLocation' }")
)]
#[cfg_attr(feature = "salvo", derive(salvo::oapi::ToSchema))]
pub enum AssetLocation {
    Remote(Url),
    Local(PathBuf),
}

impl AssetLocation {
    #[allow(clippy::wrong_self_convention)]
    async fn to_local(self, downloader: &impl ResourceDownloader, to: &Path) -> Result<Self> {
        let Self::Remote(url) = self else {
            return Ok(self);
        };

        let path = to.join(url_to_filename(&url));
        if path.exists() {
            return Ok(Self::Local(path));
        }

        downloader.download_to(&url, &path).await?;
        Ok(Self::Local(path))
    }
}

/// Serialized as a single string: a url for remote assets, a filesystem path for local ones.
impl From<AssetLocation> for String {
    fn from(value: AssetLocation) -> Self {
        match value {
            AssetLocation::Remote(url) => url.to_string(),
            AssetLocation::Local(path) => path.to_string_lossy().into_owned(),
        }
    }
}

impl From<String> for AssetLocation {
    fn from(value: String) -> Self {
        // only a scheme-qualified url (e.g. `https://...`) is remote; windows paths like `C:\...`
        // parse as a url with a single-letter scheme, so require the `://` authority separator.
        if value.contains("://")
            && let Ok(url) = Url::parse(&value)
        {
            Self::Remote(url)
        } else {
            Self::Local(PathBuf::from(value))
        }
    }
}

impl JsonSchema for AssetLocation {
    fn schema_name() -> Cow<'static, str> {
        "AssetLocation".into()
    }

    fn json_schema(_generator: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "string" })
    }
}

fn url_to_filename(url: &Url) -> String {
    let mut hasher = std::hash::DefaultHasher::new();
    url.as_str().hash(&mut hasher);

    let ext = url
        .path_segments()
        .and_then(|mut s| s.next_back())
        .and_then(|s| s.rsplit_once('.'))
        .map_or("file", |(_, ext)| ext);

    format!("{:016x}.{ext}", hasher.finish())
}
