//! Settings: defaults, then the settings file, then environment variables.

use std::fmt;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serde::Deserialize;

use crate::contracts::PathMapping;

/// Environment variables that replace a setting, as (name, section, key).
/// An empty section means the top level.
const ENV: &[(&str, &str, &str)] = &[
    ("VIBEDIGGER_LISTEN", "", "listen"),
    ("VIBEDIGGER_PASSWORD", "", "password"),
    ("VIBEDIGGER_DATA_DIR", "", "data_dir"),
    ("VIBEDIGGER_MUSIC_DIR", "library", "music_dir"),
    ("VIBEDIGGER_DOWNLOADS_DIR", "library", "downloads_dir"),
    ("VIBEDIGGER_IMPORT_DIR", "library", "import_dir"),
    ("VIBEDIGGER_SLSKD_URL", "slskd", "url"),
    ("VIBEDIGGER_SLSKD_API_KEY", "slskd", "api_key"),
    ("VIBEDIGGER_PROWLARR_URL", "prowlarr", "url"),
    ("VIBEDIGGER_PROWLARR_API_KEY", "prowlarr", "api_key"),
    ("VIBEDIGGER_QBITTORRENT_URL", "qbittorrent", "url"),
    ("VIBEDIGGER_QBITTORRENT_USERNAME", "qbittorrent", "username"),
    ("VIBEDIGGER_QBITTORRENT_PASSWORD", "qbittorrent", "password"),
    ("VIBEDIGGER_QBITTORRENT_CATEGORY", "qbittorrent", "category"),
    ("VIBEDIGGER_QBITTORRENT_PATH", "qbittorrent", "path"),
    (
        "VIBEDIGGER_QBITTORRENT_LOCAL_PATH",
        "qbittorrent",
        "local_path",
    ),
    ("VIBEDIGGER_MEDIA_SERVER", "media_server", "provider"),
    ("VIBEDIGGER_MEDIA_SERVER_URL", "media_server", "url"),
    ("VIBEDIGGER_MEDIA_SERVER_TOKEN", "media_server", "token"),
    (
        "VIBEDIGGER_MEDIA_SERVER_MUSIC_PATH",
        "media_server",
        "music_path",
    ),
    ("VIBEDIGGER_LISTENING", "listening", "provider"),
    ("VIBEDIGGER_LISTENING_USER", "listening", "user"),
    ("VIBEDIGGER_LISTENING_TOKEN", "listening", "token"),
    ("VIBEDIGGER_METADATA_COUNTRY", "metadata", "country"),
    ("VIBEDIGGER_METADATA_CONTACT", "metadata", "contact"),
    ("VIBEDIGGER_ACOUSTID_APP_KEY", "acoustid", "app_key"),
    ("VIBEDIGGER_ACOUSTID_USER_KEY", "acoustid", "user_key"),
    ("VIBEDIGGER_DISCOGS_TOKEN", "discogs", "token"),
];
const PREFIX: &str = "VIBEDIGGER_";
/// Read elsewhere: the settings file's path, and the log level.
const OTHER_ENV: &[&str] = &["VIBEDIGGER_CONFIG", "VIBEDIGGER_LOG"];

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub listen: SocketAddr,
    /// Asked for by the browser, with any user name. Without one there is no login.
    pub password: Option<Secret>,
    /// Holds the database.
    pub data_dir: PathBuf,
    pub library: Library,
    pub slskd: Option<Slskd>,
    /// Torrents need both of these.
    pub prowlarr: Option<Prowlarr>,
    pub qbittorrent: Option<QBittorrent>,
    pub media_server: Option<MediaServer>,
    pub listening: Listening,
    pub metadata: Metadata,
    pub acoustid: Option<Acoustid>,
    /// Pressings, labels and catalog numbers for the Import page.
    pub discogs: Option<Discogs>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Discogs {
    pub token: Secret,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Library {
    pub music_dir: PathBuf,
    /// Where slskd's finished downloads appear, as this app sees them.
    pub downloads_dir: PathBuf,
    /// Files of the user's own that the Import page offers. It need not exist.
    pub import_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slskd {
    /// Either can be left for the settings page to fill in.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub api_key: Secret,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prowlarr {
    /// Either can be left for the settings page to fill in.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub api_key: Secret,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QBittorrent {
    #[serde(default)]
    pub url: String,
    /// Both can be left out if it lets this app in without them.
    pub username: Option<String>,
    pub password: Option<Secret>,
    /// Its folder for torrents of this app comes from the category.
    #[serde(default = "own_category")]
    pub category: String,
    /// One folder as it sees it, and the same folder as this app sees it.
    pub path: Option<PathBuf>,
    pub local_path: Option<PathBuf>,
}

fn own_category() -> String {
    "vibedigger".into()
}

impl QBittorrent {
    pub fn login(&self) -> anyhow::Result<Option<(&str, &str)>> {
        match (&self.username, &self.password) {
            (Some(name), Some(password)) => Ok(Some((name, password.expose()))),
            (None, None) => Ok(None),
            _ => bail!("qbittorrent needs both username and password, or neither"),
        }
    }

    pub fn mapping(&self) -> PathMapping {
        let theirs = self.path.clone().unwrap_or_else(|| "/".into());
        PathMapping {
            ours: self.local_path.clone().unwrap_or_else(|| theirs.clone()),
            theirs,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaServer {
    pub provider: MediaServerKind,
    pub url: String,
    pub token: Secret,
    /// The music folder as the media server sees it, when that differs.
    pub music_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaServerKind {
    Plex,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Listening {
    pub provider: ListeningKind,
    pub user: Option<String>,
    pub token: Option<Secret>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ListeningKind {
    /// No history: start from the artists with the most owned tracks.
    #[default]
    Owned,
    ListenBrainz,
}

/// Where artists and releases are looked up. No service here needs a key.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Metadata {
    /// The store to look in first, as two letters.
    pub country: String,
    /// A web address or email that is sent with each request. MusicBrainz asks
    /// for one, to write to when an app misbehaves instead of blocking it.
    pub contact: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Acoustid {
    pub app_key: Secret,
    /// Needed from 1 January 2027.
    pub user_key: Secret,
}

/// A key or token. Printing it shows that it is set, not what it is.
#[derive(Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("(hidden)")
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: SocketAddr::from(([127, 0, 0, 1], 8077)),
            password: None,
            data_dir: "data".into(),
            library: Library::default(),
            slskd: None,
            prowlarr: None,
            qbittorrent: None,
            media_server: None,
            listening: Listening::default(),
            metadata: Metadata::default(),
            acoustid: None,
            discogs: None,
        }
    }
}

impl Default for Metadata {
    fn default() -> Self {
        Self {
            country: "US".into(),
            contact: None,
        }
    }
}

impl Default for Library {
    fn default() -> Self {
        Self {
            music_dir: "/data/music".into(),
            downloads_dir: "/data/downloads".into(),
            import_dir: "/data/import".into(),
        }
    }
}

impl Config {
    /// Reads the file if one is given, then the environment.
    pub fn load(file: Option<&Path>) -> anyhow::Result<Self> {
        let text = match file {
            Some(path) => std::fs::read_to_string(path)
                .with_context(|| format!("cannot read the settings file {}", path.display()))?,
            None => String::new(),
        };
        Self::from_parts(
            &text,
            std::env::vars_os().filter_map(|(name, value)| {
                Some((name.into_string().ok()?, value.into_string().ok()?))
            }),
        )
    }

    fn from_parts(file: &str, env: impl Iterator<Item = (String, String)>) -> anyhow::Result<Self> {
        let mut table: toml::Table = file.parse().context("the settings file is not valid")?;
        for (name, value) in env.filter(|(name, _)| name.starts_with(PREFIX)) {
            if OTHER_ENV.contains(&name.as_str()) {
                continue;
            }
            let Some((_, section, key)) = ENV.iter().find(|(known, ..)| *known == name) else {
                bail!("{name} is not a known setting");
            };
            // Compose files often pass an unset variable as an empty one.
            if value.is_empty() {
                continue;
            }
            let target = if section.is_empty() {
                &mut table
            } else {
                table
                    .entry(*section)
                    .or_insert_with(|| toml::Table::new().into())
                    .as_table_mut()
                    .with_context(|| format!("[{section}] must be a section"))?
            };
            target.insert((*key).to_owned(), value.into());
        }
        // toml's own message would quote the line, which can hold a key.
        let config: Self = { table.try_into() }.map_err(|error: toml::de::Error| {
            anyhow::anyhow!("wrong setting: {}", error.message())
        })?;
        // It would look like a login and let everybody in.
        if (config.password.as_ref()).is_some_and(|password| password.expose().is_empty()) {
            bail!("the password is empty. Leave it out if you want none");
        }
        if let Some(client) = &config.qbittorrent
            && client.local_path.is_some()
            && client.path.is_none()
        {
            bail!("qbittorrent.local_path needs qbittorrent.path, the same folder as it sees it");
        }
        Ok(config)
    }

    pub fn database_file(&self) -> PathBuf {
        self.data_dir.join("vibedigger.db")
    }

    /// Whether anyone who reaches the address can use the app.
    pub fn is_open_to_others(&self) -> bool {
        self.password.is_none() && !self.listen.ip().is_loopback()
    }

    /// The music folder here and in the media server.
    pub fn music_mapping(&self) -> PathMapping {
        let theirs = self
            .media_server
            .as_ref()
            .and_then(|m| m.music_path.clone());
        mapping(&self.library.music_dir, theirs)
    }
}

fn mapping(ours: &Path, theirs: Option<PathBuf>) -> PathMapping {
    PathMapping {
        ours: ours.to_owned(),
        theirs: theirs.unwrap_or_else(|| ours.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(file: &str, env: &[(&str, &str)]) -> anyhow::Result<Config> {
        let env = env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned()));
        Config::from_parts(file, env)
    }

    #[test]
    fn works_with_no_settings_and_only_listens_locally() {
        let config = read("", &[]).unwrap();
        assert!(config.listen.ip().is_loopback());
        assert_eq!(config.listening.provider, ListeningKind::Owned);
        assert!(config.media_server.is_none());
        assert!(!config.is_open_to_others());
        let env = [("VIBEDIGGER_LISTEN", "0.0.0.0:80")];
        assert!(read("", &env).unwrap().is_open_to_others());
        assert!(!read("password = 'x'", &env).unwrap().is_open_to_others());
    }

    #[test]
    fn environment_wins_over_the_file() {
        let file = "listen = '127.0.0.1:1'\n[slskd]\nurl = 'http://a'\napi_key = 'from file'";
        let env = [
            ("VIBEDIGGER_SLSKD_API_KEY", "from env"),
            ("VIBEDIGGER_LISTEN", ""),
            ("HOME", "/root"),
        ];
        let config = read(file, &env).unwrap();
        assert_eq!(config.listen.port(), 1);
        let slskd = config.slskd.unwrap();
        assert_eq!(
            (slskd.url.as_str(), slskd.api_key.expose()),
            ("http://a", "from env")
        );
    }

    #[test]
    fn a_provider_can_be_set_up_from_the_environment_alone() {
        let env = [
            ("VIBEDIGGER_MEDIA_SERVER", "plex"),
            ("VIBEDIGGER_MEDIA_SERVER_URL", "http://plex:32400"),
            ("VIBEDIGGER_MEDIA_SERVER_TOKEN", "t"),
            ("VIBEDIGGER_MEDIA_SERVER_MUSIC_PATH", "/music"),
        ];
        let mapping = read("", &env).unwrap().music_mapping();
        assert_eq!(mapping.ours, Path::new("/data/music"));
        assert_eq!(mapping.theirs, Path::new("/music"));
    }

    #[test]
    fn mistakes_are_reported_and_secrets_stay_hidden() {
        assert!(read("lisen = 'x'", &[]).is_err());
        assert!(read("", &[("VIBEDIGGER_SLSKD_KEY", "x")]).is_err());
        assert!(read("password = ''", &[]).is_err());
        let env = [
            ("VIBEDIGGER_QBITTORRENT_URL", "http://q"),
            ("VIBEDIGGER_QBITTORRENT_LOCAL_PATH", "/x"),
        ];
        assert!(read("", &env).is_err());
        assert!(read("[media_server]\nprovider = 'winamp'", &[]).is_err());

        let error = read("[slskd]\nkey = 'hunter2'", &[]).unwrap_err();
        assert!(!format!("{error:?}").contains("hunter2"));
        let config = read("[slskd]\nurl = 'u'\napi_key = 'hunter2'", &[]).unwrap();
        assert!(!format!("{config:?}").contains("hunter2"));
    }
}
