//! LRCLIB: lyrics that people wrote down, many with times.

use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{Answer, Lyrics, LyricsSource, Outcome, Provider, ProviderError, Singing};
use crate::rules::songs::{Same, Track, same_song, without_guests};

pub const URL: &str = "https://lrclib.net";
const NAME: &str = "LRCLIB";

/// It names no limit. This is slow enough for a service that is free.
const MANNERS: Manners = Manners {
    gap: Duration::from_millis(500),
    rest: Duration::from_secs(30),
    forbidden_means_busy: false,
    trouble: |_| Trouble::Other,
};

pub struct Lrclib {
    service: Service,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Found {
    track_name: Option<String>,
    artist_name: Option<String>,
    /// In seconds.
    duration: Option<f64>,
    #[serde(default)]
    instrumental: bool,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

impl Found {
    fn read(self) -> Option<Lyrics> {
        let full = |text: Option<String>| text.filter(|text| !text.trim().is_empty());
        if let Some(text) = full(self.synced_lyrics) {
            Some(Lyrics::Timed(text))
        } else if let Some(text) = full(self.plain_lyrics) {
            Some(Lyrics::Plain(text))
        } else {
            self.instrumental.then_some(Lyrics::Instrumental)
        }
    }

    /// The difference in length, if it is surely the song.
    fn distance(&self, song: &Singing) -> Option<u64> {
        let length = Duration::try_from_secs_f64(self.duration?).ok()?;
        let length = u64::try_from(length.as_millis()).ok()?;
        let track = |title, artist, duration_ms| Track {
            title,
            artist,
            duration_ms: Some(duration_ms),
            recording_mbid: None,
            isrc: None,
        };
        let found = track(
            self.track_name.as_deref()?,
            self.artist_name.as_deref()?,
            length,
        );
        let wanted = track(&song.title, &song.artist, song.duration_ms);
        (same_song(&found, &wanted) == Same::Yes).then(|| length.abs_diff(song.duration_ms))
    }
}

impl Lrclib {
    pub fn new(client: Client, url: &str) -> Self {
        Self {
            service: Service::new(client, url, MANNERS),
        }
    }

    async fn find(&self, song: &Singing) -> Result<Option<Lyrics>, ProviderError> {
        let seconds = ((song.duration_ms + 500) / 1000).to_string();
        let query = [
            ("track_name", song.title.as_str()),
            ("artist_name", &song.artist),
            ("album_name", &song.album),
            ("duration", &seconds),
        ];
        let exact: Option<Found> = self.service.get("/api/get", &query).await?;
        let exact = exact.and_then(Found::read);
        if let Some(lyrics) = exact.filter(|lyrics| !matches!(lyrics, Lyrics::Plain(_))) {
            return Ok(Some(lyrics));
        }
        // It may list the song under another album, or with other guests.
        let artist = without_guests(&song.artist);
        let query = [
            ("track_name", song.title.as_str()),
            ("artist_name", artist.trim()),
        ];
        let list: Option<Vec<Found>> = self.service.get("/api/search", &query).await?;
        let fitting = list.unwrap_or_default().into_iter().filter_map(|found| {
            let distance = found.distance(song)?;
            let lyrics = found.read()?;
            let worth = match lyrics {
                Lyrics::Timed(_) => 0,
                Lyrics::Plain(_) => 1,
                Lyrics::Instrumental => 2,
            };
            Some(((worth, distance), lyrics))
        });
        let best = fitting.min_by_key(|(order, _)| *order);
        Ok(best.map(|(_, lyrics)| lyrics))
    }
}

impl Provider for Lrclib {
    fn id(&self) -> &'static str {
        "lrclib"
    }

    fn name(&self) -> &'static str {
        NAME
    }
}

impl LyricsSource for Lrclib {
    fn lyrics<'a>(&'a self, song: &'a Singing) -> Answer<'a, Outcome<Lyrics>> {
        Box::pin(async move { self.find(song).await.into() })
    }
}
