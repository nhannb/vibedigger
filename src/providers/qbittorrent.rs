//! qBittorrent: downloading torrents.
//!
//! Read from qBittorrent's own source, for versions 4.5 to 5.
//!
//! Each torrent of this app has a tag of its own, and every request here first
//! looks for that tag. So the user's other torrents cannot be touched.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use reqwest::header::{CONTENT_TYPE, COOKIE, REFERER, SET_COOKIE};
use reqwest::{Client, Method, RequestBuilder, StatusCode};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use tokio::sync::Mutex;

use super::http::path_part;
use crate::contracts::{
    Answer, Outcome, PathMapping, Provider, ProviderError, Torrent, TorrentClient, TorrentFile,
    TorrentSource, TorrentState,
};

const NAME: &str = "qBittorrent";
const BOUNDARY: &str = "vibedigger-5f0c1d8e7b9a4c26";

pub struct QBittorrent {
    client: Client,
    url: String,
    /// The name and password. Without them it must let this address in.
    login: Option<(String, String)>,
    category: String,
    folders: PathMapping,
    cookie: Mutex<Option<String>>,
}

#[derive(Deserialize)]
struct Info {
    hash: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    tags: String,
    #[serde(default)]
    ratio: f64,
    #[serde(default)]
    save_path: String,
    /// Where it is until it is complete, if that is another place.
    #[serde(default)]
    download_path: String,
}

#[derive(Deserialize)]
struct Category {
    #[serde(default, rename = "savePath")]
    save_path: String,
}

#[derive(Deserialize)]
struct File {
    index: usize,
    name: String,
    size: u64,
    #[serde(default)]
    progress: f64,
    #[serde(default)]
    priority: i64,
}

/// A request's content, so that it can be sent again after a login.
enum Body {
    None,
    Form(String),
    Parts(Vec<u8>),
}

fn form(fields: &[(&str, &str)]) -> Body {
    let fields = fields.iter();
    let fields = fields.map(|(name, value)| format!("{name}={}", path_part(value)));
    Body::Form(fields.collect::<Vec<_>>().join("&"))
}

fn state(text: &str) -> TorrentState {
    match text {
        "metaDL" | "forcedMetaDL" => TorrentState::Preparing,
        "moving" | "allocating" => TorrentState::Preparing,
        text if text.starts_with("checking") => TorrentState::Preparing,
        "error" => TorrentState::Failed("it reports an error".into()),
        "missingFiles" => TorrentState::Failed("its files are missing".into()),
        text if text.starts_with("stopped") || text.starts_with("paused") => TorrentState::Stopped,
        _ => TorrentState::Running,
    }
}

impl QBittorrent {
    pub fn new(
        client: Client,
        url: &str,
        login: Option<(&str, &str)>,
        category: &str,
        folders: PathMapping,
    ) -> Self {
        Self {
            client,
            url: url.trim_end_matches('/').to_owned(),
            login: login.map(|(name, password)| (name.to_owned(), password.to_owned())),
            category: category.to_owned(),
            folders,
            cookie: Mutex::default(),
        }
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        let request = self
            .client
            .request(method, format!("{}/api/v2/{path}", self.url));
        // It refuses requests that seem to come from another site.
        request.header(REFERER, &self.url)
    }

    async fn log_in(&self) -> Result<(), ProviderError> {
        let Some((name, password)) = &self.login else {
            return Err(ProviderError::Unauthorized);
        };
        let Body::Form(body) = form(&[("username", name), ("password", password)]) else {
            return Err(ProviderError::Unauthorized);
        };
        let request = self.request(Method::POST, "auth/login").body(body);
        let request = request.header(CONTENT_TYPE, "application/x-www-form-urlencoded");
        let answer = request.send().await.map_err(unreachable)?;
        if answer.status() == StatusCode::FORBIDDEN {
            let text = "too many failed logins, so it blocks this address for a while";
            return Err(ProviderError::BadResponse(text.into()));
        }
        // Its name differs between versions.
        let cookies = answer.headers().get_all(SET_COOKIE).iter();
        let cookies = cookies.filter_map(|cookie| cookie.to_str().ok()?.split(';').next());
        let cookie = cookies.collect::<Vec<_>>().join("; ");
        let is_success = answer.status().is_success();
        let text = answer.text().await.map_err(unreachable)?;
        if !is_success || text.trim() == "Fails." {
            return Err(ProviderError::Unauthorized);
        }
        *self.cookie.lock().await = Some(cookie).filter(|cookie| !cookie.is_empty());
        Ok(())
    }

    /// The status and text of an answer. Logs in when it has to.
    async fn ask(
        &self,
        method: Method,
        path: &str,
        body: &Body,
    ) -> Result<(StatusCode, String), ProviderError> {
        let mut has_logged_in = false;
        loop {
            let mut request = self.request(method.clone(), path);
            if let Some(cookie) = self.cookie.lock().await.clone() {
                request = request.header(COOKIE, cookie);
            }
            request = match body {
                Body::None => request,
                Body::Form(text) => request
                    .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(text.clone()),
                Body::Parts(parts) => request
                    .header(
                        CONTENT_TYPE,
                        format!("multipart/form-data; boundary={BOUNDARY}"),
                    )
                    .body(parts.clone()),
            };
            let answer = request.send().await.map_err(unreachable)?;
            let status = answer.status();
            if matches!(status, StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED) {
                if has_logged_in {
                    return Err(ProviderError::Unauthorized);
                }
                self.log_in().await?;
                has_logged_in = true;
                continue;
            }
            if status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::SERVICE_UNAVAILABLE
            {
                return Err(ProviderError::RateLimited);
            }
            if status.is_server_error() {
                return Err(ProviderError::Unreachable(status.to_string()));
            }
            let text = answer.text().await.map_err(unreachable)?;
            return Ok((status, text));
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<Option<T>, ProviderError> {
        let (status, text) = self.ask(Method::GET, path, &Body::None).await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        if !status.is_success() {
            return Err(ProviderError::BadResponse(status.to_string()));
        }
        let read = serde_json::from_str(&text);
        read.map(Some)
            .map_err(|error| ProviderError::BadResponse(error.to_string()))
    }

    async fn post(&self, path: &str, body: &Body) -> Result<StatusCode, ProviderError> {
        let (status, _) = self.ask(Method::POST, path, body).await?;
        Ok(status)
    }

    async fn info(&self, label: &str) -> Result<Option<Info>, ProviderError> {
        let path = format!("torrents/info?tag={}", path_part(label));
        let list: Vec<Info> = self.get(&path).await?.unwrap_or_default();
        // Checked here too: an old version ignores what it does not know.
        let is_ours = |info: &Info| info.tags.split(',').any(|tag| tag.trim() == label);
        Ok(list.into_iter().find(is_ours))
    }

    async fn our_hash(&self, label: &str) -> Result<String, ProviderError> {
        let found = self.info(label).await?;
        let gone = || ProviderError::BadResponse("the torrent is gone".into());
        found.map(|info| info.hash).ok_or_else(gone)
    }

    async fn list_files(&self, label: &str) -> Result<Option<Vec<TorrentFile>>, ProviderError> {
        let Some(info) = self.info(label).await? else {
            return Ok(None);
        };
        let path = format!("torrents/files?hash={}", path_part(&info.hash));
        let files: Option<Vec<File>> = self.get(&path).await?;
        let files = files.unwrap_or_default().into_iter().map(|file| {
            let done = if file.progress >= 1.0 {
                file.size
            } else {
                // Rounded, it must not look complete.
                let done = (file.size as f64 * file.progress.max(0.0)) as u64;
                done.min(file.size.saturating_sub(1))
            };
            TorrentFile {
                place: file.index,
                path: file.name,
                size: file.size,
                done,
                is_wanted: file.priority > 0,
            }
        });
        Ok(Some(files.collect()))
    }

    fn ours(&self, path: &str) -> Result<PathBuf, ProviderError> {
        let root = self.folders.theirs.as_path();
        if Path::new(path) == root {
            return Ok(self.folders.ours.clone());
        }
        self.folders.to_ours(path).map_err(|_| {
            let theirs = self.folders.theirs.display();
            ProviderError::BadResponse(format!("it saves to {path}, which is not in {theirs}"))
        })
    }

    async fn look_up(&self, label: &str) -> Result<Option<Torrent>, ProviderError> {
        let Some(info) = self.info(label).await? else {
            return Ok(None);
        };
        let places = [&info.save_path, &info.download_path].into_iter();
        let places = places.filter(|path| !path.is_empty());
        Ok(Some(Torrent {
            state: state(&info.state),
            // It says -1 for one that is too large to tell.
            ratio: if info.ratio < 0.0 {
                f64::INFINITY
            } else {
                info.ratio
            },
            folders: places
                .map(|path| self.ours(path))
                .collect::<Result<_, _>>()?,
        }))
    }

    /// Where it saves torrents of the category, as it sees it.
    async fn category_folder(&self) -> Result<String, ProviderError> {
        let (status, text) = self
            .ask(Method::GET, "app/defaultSavePath", &Body::None)
            .await?;
        done(status)?;
        let default = text.trim().trim_end_matches(['/', '\\']).to_owned();
        let known: Option<HashMap<String, Category>> = self.get("torrents/categories").await?;
        let category = known.and_then(|mut known| known.remove(&self.category));
        let own = category
            .map(|category| category.save_path)
            .unwrap_or_default();
        let own = own.trim_end_matches(['/', '\\']);
        let is_absolute = own.starts_with(['/', '\\']) || own.get(1..2) == Some(":");
        Ok(match own {
            "" if self.category.is_empty() => default,
            "" => format!("{default}/{}", self.category),
            own if is_absolute => own.to_owned(),
            own => format!("{default}/{own}"),
        })
    }

    /// The fields for a new torrent. A .torrent file waits until it is started.
    /// A magnet link has to run until it knows its files, and then stops.
    fn new_torrent(&self, source: &TorrentSource, label: &str, folder: &str) -> Body {
        let is_file = matches!(source, TorrentSource::File(_)).to_string();
        let mut fields = vec![
            ("category", self.category.as_str()),
            ("tags", label),
            ("stopped", &is_file),
            // The same in version 4.
            ("paused", &is_file),
            // In a folder of its own: two torrents can have files of the same
            // name, and one would then write into the other's.
            ("savepath", folder),
            ("autoTMM", "false"),
            ("useDownloadPath", "false"),
            ("contentLayout", "Original"),
            // This app decides when it goes, after it has the files.
            ("ratioLimit", "-1"),
            ("seedingTimeLimit", "-1"),
            ("inactiveSeedingTimeLimit", "-1"),
        ];
        if let TorrentSource::Magnet(link) = source {
            fields.push(("stopCondition", "MetadataReceived"));
            fields.push(("urls", link));
        }
        let mut parts = Vec::new();
        for (name, value) in fields {
            let head = format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"");
            parts.extend_from_slice(format!("{head}\r\n\r\n{value}\r\n").as_bytes());
        }
        if let TorrentSource::File(file) = source {
            let head = "Content-Disposition: form-data; name=\"torrents\"; filename=\"a.torrent\"";
            let kind = "Content-Type: application/x-bittorrent";
            parts.extend_from_slice(format!("--{BOUNDARY}\r\n{head}\r\n{kind}\r\n\r\n").as_bytes());
            parts.extend_from_slice(file);
            parts.extend_from_slice(b"\r\n");
        }
        parts.extend_from_slice(format!("--{BOUNDARY}--\r\n").as_bytes());
        Body::Parts(parts)
    }
}

fn unreachable(error: reqwest::Error) -> ProviderError {
    ProviderError::Unreachable(error.without_url().to_string())
}

fn done(status: StatusCode) -> Result<(), ProviderError> {
    if status.is_success() {
        Ok(())
    } else {
        Err(ProviderError::BadResponse(status.to_string()))
    }
}

impl Provider for QBittorrent {
    fn id(&self) -> &'static str {
        "qbittorrent"
    }

    fn name(&self) -> &'static str {
        NAME
    }
}

impl TorrentClient for QBittorrent {
    fn check(&self) -> Answer<'_, Result<PathBuf, ProviderError>> {
        Box::pin(async move { self.ours(&self.category_folder().await?) })
    }

    fn knows<'a>(&'a self, hash: &'a str) -> Answer<'a, Result<bool, ProviderError>> {
        Box::pin(async move {
            let path = format!("torrents/info?hashes={}", path_part(hash));
            let list: Option<Vec<Info>> = self.get(&path).await?;
            let mut list = list.unwrap_or_default().into_iter();
            Ok(list.any(|info| info.hash.eq_ignore_ascii_case(hash)))
        })
    }

    fn add<'a>(
        &'a self,
        source: &'a TorrentSource,
        label: &'a str,
    ) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            let folder = format!("{}/{label}", self.category_folder().await?);
            // Before anything is loaded that could not be found.
            self.ours(&folder)?;
            let body = self.new_torrent(source, label, &folder);
            let (status, text) = self.ask(Method::POST, "torrents/add", &body).await?;
            if status == StatusCode::CONFLICT || text.trim() == "Fails." {
                let text = "it did not take the torrent, or has it already";
                return Err(ProviderError::BadResponse(text.into()));
            }
            done(status)
        })
    }

    fn find<'a>(&'a self, label: &'a str) -> Answer<'a, Outcome<Torrent>> {
        Box::pin(async move { self.look_up(label).await.into() })
    }

    fn files<'a>(&'a self, label: &'a str) -> Answer<'a, Outcome<Vec<TorrentFile>>> {
        Box::pin(async move { Outcome::list(self.list_files(label).await) })
    }

    fn choose<'a>(
        &'a self,
        label: &'a str,
        files: &'a [usize],
        is_wanted: bool,
    ) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            if files.is_empty() {
                return Ok(());
            }
            let hash = self.our_hash(label).await?;
            let files: Vec<String> = files.iter().map(ToString::to_string).collect();
            let priority = if is_wanted { "1" } else { "0" };
            let fields = [
                ("hash", &hash[..]),
                ("id", &files.join("|")),
                ("priority", priority),
            ];
            done(self.post("torrents/filePrio", &form(&fields)).await?)
        })
    }

    fn start<'a>(&'a self, label: &'a str) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            let hash = self.our_hash(label).await?;
            let body = form(&[("hashes", &hash)]);
            match self.post("torrents/start", &body).await? {
                // Its name in version 4.
                StatusCode::NOT_FOUND => done(self.post("torrents/resume", &body).await?),
                status => done(status),
            }
        })
    }

    fn remove<'a>(&'a self, label: &'a str) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            let Some(info) = self.info(label).await? else {
                return Ok(());
            };
            let fields = [("hashes", &info.hash[..]), ("deleteFiles", "true")];
            done(self.post("torrents/delete", &form(&fields)).await?)
        })
    }
}
