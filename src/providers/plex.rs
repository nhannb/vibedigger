//! Plex: telling it which folders to look at again.

mod playlists;
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::Mutex;
use tokio::time::Instant;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{Answer, LibraryPath, MediaServer, PathMapping, Provider, ProviderError};

const MANNERS: Manners = Manners {
    gap: Duration::from_millis(200),
    rest: Duration::from_secs(5),
    forbidden_means_busy: false,
    trouble: |_| Trouble::Other,
};
/// A scan of a whole library is slow, so it is not asked for more often.
const FULL_SCAN_EVERY: Duration = Duration::from_secs(600);

pub struct Plex {
    service: Service,
    music: PathMapping,
    full_scan: Mutex<Option<Instant>>,
}

#[derive(Deserialize)]
struct Answered {
    #[serde(rename = "MediaContainer")]
    container: Sections,
}

#[derive(Deserialize)]
struct Sections {
    #[serde(rename = "Directory", default)]
    sections: Vec<Section>,
}

#[derive(Deserialize)]
struct Section {
    key: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "Location", default)]
    locations: Vec<Location>,
}

#[derive(Deserialize)]
struct Location {
    path: String,
}

impl Plex {
    /// `music` is the music folder here and as Plex sees it.
    pub fn new(client: Client, url: &str, token: &str, music: PathMapping) -> Self {
        Self {
            service: Service::new(client, url, MANNERS)
                .with_header("x-plex-token", token)
                .with_header("accept", "application/json"),
            music,
            full_scan: Mutex::default(),
        }
    }

    /// The ids of the music libraries that hold the music folder or a part of
    /// it.
    async fn sections(&self) -> Result<Vec<String>, ProviderError> {
        let answer: Option<Answered> = self.service.get("/library/sections", &[]).await?;
        let sections = answer.map(|answer| answer.container.sections);
        let mut sections = sections.unwrap_or_default();
        let folder = &self.music.theirs;
        sections.retain(|section| {
            let mut places = section.locations.iter().map(|place| &place.path);
            section.kind == "artist"
                && places.any(|place| {
                    folder.starts_with(place) || {
                        let place: &std::path::Path = place.as_ref();
                        place.starts_with(folder)
                    }
                })
        });
        if sections.is_empty() {
            let text = format!(
                "no music library there has the folder {}. Set media_server.music_path to the \
                 music folder as Plex sees it",
                folder.display()
            );
            return Err(ProviderError::BadResponse(text));
        }
        Ok(sections.into_iter().map(|section| section.key).collect())
    }

    async fn refresh(&self, section: &str, folder: Option<&str>) -> Result<(), ProviderError> {
        let path = format!("/library/sections/{section}/refresh");
        let query: Vec<(&str, &str)> = folder.map(|path| ("path", path)).into_iter().collect();
        self.service.get::<Value>(&path, &query).await.map(drop)
    }

    async fn scan_all(&self, sections: &[String]) -> Result<(), ProviderError> {
        let mut last = self.full_scan.lock().await;
        if last.is_some_and(|at| at.elapsed() < FULL_SCAN_EVERY) {
            // The caller keeps the folders, and asks again later.
            return Err(ProviderError::RateLimited);
        }
        for section in sections {
            self.refresh(section, None).await?;
        }
        *last = Some(Instant::now());
        Ok(())
    }
}

impl Provider for Plex {
    fn id(&self) -> &'static str {
        "plex"
    }

    fn name(&self) -> &'static str {
        "Plex"
    }
}

impl MediaServer for Plex {
    fn publish<'a>(
        &'a self,
        list: &'a crate::contracts::Playlist,
    ) -> Answer<'a, Result<crate::contracts::Published, ProviderError>> {
        Box::pin(self.publish_list(list))
    }

    fn check(&self) -> Answer<'_, Result<(), ProviderError>> {
        Box::pin(async move { self.sections().await.map(drop) })
    }

    fn folders_changed<'a>(
        &'a self,
        folders: &'a [LibraryPath],
    ) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            let sections = self.sections().await?;
            for folder in folders {
                let theirs = if folder.as_str().is_empty() {
                    self.music.theirs.clone()
                } else {
                    self.music.theirs.join(folder.as_str())
                };
                for section in &sections {
                    let path = theirs.to_string_lossy();
                    match self.refresh(section, Some(&path)).await {
                        // It answers, but not to a request for one folder.
                        Err(ProviderError::BadResponse(_)) => {
                            return self.scan_all(&sections).await;
                        }
                        answer => answer?,
                    }
                }
            }
            Ok(())
        })
    }
}
