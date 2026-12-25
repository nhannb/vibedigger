//! Prowlarr: searching the torrent sites that it knows.
//!
//! Read from Prowlarr's own source.

use std::time::Duration;

use reqwest::header::LOCATION;
use reqwest::{Client, StatusCode};
use serde::Deserialize;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{
    Answer, Outcome, Provider, ProviderError, TorrentOffer, TorrentSearch, TorrentSource,
};

const NAME: &str = "Prowlarr";
/// Music, with every kind of file.
const AUDIO: &str = "3000";
/// Every torrent site, and no other kind.
const TORRENT_SITES: &str = "-2";
/// The file of a large album is some hundred kilobytes.
const LARGEST_FILE: usize = 10 * 1024 * 1024;
const MOST_REDIRECTS: usize = 5;

/// It asks every site at once, so one search after the other is enough.
const MANNERS: Manners = Manners {
    gap: Duration::from_secs(2),
    rest: Duration::from_secs(30),
    forbidden_means_busy: false,
    trouble: |_| Trouble::Other,
};

pub struct Prowlarr {
    service: Service,
    client: Client,
    url: String,
    key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    guid: Option<String>,
    title: Option<String>,
    indexer: Option<String>,
    #[serde(default)]
    size: u64,
    seeders: Option<u32>,
    protocol: Option<String>,
    info_hash: Option<String>,
    magnet_url: Option<String>,
    download_url: Option<String>,
}

#[derive(Deserialize)]
struct Indexer {
    #[serde(default)]
    enable: bool,
    protocol: Option<String>,
}

impl Prowlarr {
    /// The client must not follow redirects: some sites lead to a magnet link.
    pub fn new(client: Client, url: &str, key: &str) -> Self {
        Self {
            service: Service::new(client.clone(), url, MANNERS).with_header("x-api-key", key),
            client,
            url: url.trim_end_matches('/').to_owned(),
            key: key.to_owned(),
        }
    }

    /// Its links hold the key, which must not get into the database.
    fn without_key(link: &str) -> String {
        let Some((start, query)) = link.split_once('?') else {
            return link.to_owned();
        };
        let parts = query.split('&');
        let kept = parts.filter(|part| !part.to_lowercase().starts_with("apikey="));
        format!("{start}?{}", kept.collect::<Vec<_>>().join("&"))
    }

    fn offer(release: Release) -> Option<TorrentOffer> {
        if release.protocol.is_some_and(|kind| kind != "torrent") {
            return None;
        }
        let full = |text: Option<String>| text.filter(|text| !text.is_empty());
        let magnet = full(release.magnet_url);
        let link = full(release.download_url).or(magnet)?;
        let link = Self::without_key(&link);
        Some(TorrentOffer {
            id: full(release.guid).map_or_else(|| link.clone(), |id| Self::without_key(&id)),
            title: full(release.title)?,
            indexer: release.indexer.unwrap_or_else(|| NAME.into()),
            size: release.size,
            seeders: release.seeders,
            hash: full(release.info_hash).map(|hash| hash.to_lowercase()),
            link,
        })
    }

    async fn load(&self, link: &str) -> Result<Option<TorrentSource>, ProviderError> {
        let bad = |text: &str| ProviderError::BadResponse(text.into());
        let mut link = link.to_owned();
        for _ in 0..MOST_REDIRECTS {
            if link.starts_with("magnet:") {
                return Ok(Some(TorrentSource::Magnet(link)));
            }
            let mut request = self.client.get(&link);
            if link
                .strip_prefix(&self.url)
                .is_some_and(|rest| rest.starts_with('/'))
            {
                request = request.header("x-api-key", &self.key);
            }
            let unreachable =
                |error: reqwest::Error| ProviderError::Unreachable(error.without_url().to_string());
            let mut answer = request.send().await.map_err(unreachable)?;
            let status = answer.status();
            if status.is_redirection() {
                let to = answer
                    .headers()
                    .get(LOCATION)
                    .and_then(|to| to.to_str().ok());
                let to = to.ok_or_else(|| bad("a redirect to nowhere"))?;
                link = if to.starts_with("magnet:") {
                    to.to_owned()
                } else {
                    let to = answer.url().join(to);
                    to.map_err(|_| bad("a redirect to nowhere"))?.to_string()
                };
                continue;
            }
            match status {
                StatusCode::NOT_FOUND | StatusCode::GONE => return Ok(None),
                StatusCode::TOO_MANY_REQUESTS => return Err(ProviderError::RateLimited),
                StatusCode::UNAUTHORIZED => return Err(ProviderError::Unauthorized),
                status if !status.is_success() => return Err(bad(&status.to_string())),
                _ => {}
            }
            let mut file = Vec::new();
            while let Some(part) = answer.chunk().await.map_err(unreachable)? {
                file.extend_from_slice(&part);
                if file.len() > LARGEST_FILE {
                    return Err(bad("the torrent file is too large"));
                }
            }
            // A site that wants a login answers with a page.
            return if file.starts_with(b"d") {
                Ok(Some(TorrentSource::File(file)))
            } else if file.starts_with(b"magnet:") {
                let magnet = String::from_utf8_lossy(&file).trim().to_owned();
                Ok(Some(TorrentSource::Magnet(magnet)))
            } else {
                Err(bad("this is no torrent file"))
            };
        }
        Err(bad("too many redirects"))
    }
}

impl Provider for Prowlarr {
    fn id(&self) -> &'static str {
        "prowlarr"
    }

    fn name(&self) -> &'static str {
        NAME
    }
}

impl TorrentSearch for Prowlarr {
    fn check(&self) -> Answer<'_, Result<(), ProviderError>> {
        Box::pin(async move {
            let list: Option<Vec<Indexer>> = self.service.get("/api/v1/indexer", &[]).await?;
            let mut list = list.unwrap_or_default().into_iter();
            if list.any(|one| one.enable && one.protocol.as_deref() == Some("torrent")) {
                Ok(())
            } else {
                let text = "it has no torrent site that is switched on";
                Err(ProviderError::BadResponse(text.into()))
            }
        })
    }

    fn search<'a>(&'a self, text: &'a str) -> Answer<'a, Outcome<Vec<TorrentOffer>>> {
        Box::pin(async move {
            let query = [
                ("query", text),
                ("type", "search"),
                ("categories", AUDIO),
                ("indexerIds", TORRENT_SITES),
                ("limit", "100"),
            ];
            let found = self.service.get("/api/v1/search", &query).await;
            Outcome::list(found.map(|found: Option<Vec<Release>>| {
                found.map(|list| list.into_iter().filter_map(Self::offer).collect())
            }))
        })
    }

    fn fetch<'a>(&'a self, link: &'a str) -> Answer<'a, Outcome<TorrentSource>> {
        Box::pin(async move { self.load(link).await.into() })
    }
}
