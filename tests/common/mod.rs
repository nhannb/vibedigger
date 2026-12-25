//! Providers that answer from memory.
#![allow(dead_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vibedigger::contracts::{
    Answer, ArtistRecord, ArtistRef, ArtistRegistry, Biographer, Biography, Discography,
    FoundArtist, Outcome, Provider, ProviderError, Release, ReleaseSong, SimilarArtist,
    SimilarArtists,
};
use vibedigger::rules::discography::ReleaseKind;

/// Knows artists by id, and lists what they released.
#[derive(Default)]
pub struct Shelf {
    pub id: &'static str,
    pub uses_mbids: bool,
    pub artists: Vec<(FoundArtist, Vec<Release>)>,
    /// By release id.
    pub songs: HashMap<String, Vec<ReleaseSong>>,
    pub is_down: Mutex<bool>,
    /// Does not answer until this is false.
    pub is_stuck: Arc<AtomicBool>,
}

impl Shelf {
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }

    /// Adds an artist with releases written as "title, year, songs".
    pub fn artist(mut self, id: &str, name: &str, releases: &[(&str, &str, u32)]) -> Self {
        let artist = FoundArtist {
            id: id.to_owned(),
            name: name.to_owned(),
            image_url: None,
            note: None,
            weight: releases.len() as u64,
        };
        let releases = releases.iter().map(|&(title, date, tracks)| Release {
            source: self.id.to_owned(),
            id: format!("{id}/{title}/{tracks}"),
            title: title.to_owned(),
            kind: if tracks < 4 {
                ReleaseKind::Single
            } else {
                ReleaseKind::Album
            },
            date: Some(date.to_owned()),
            tracks: Some(tracks),
            explicit: None,
            cover_url: None,
            also: Vec::new(),
        });
        self.artists.push((artist, releases.collect()));
        self
    }

    /// Gives a release its songs, each with its length in seconds.
    pub fn songs(mut self, release: &str, songs: &[(&str, u64)]) -> Self {
        let songs = (1..)
            .zip(songs)
            .map(|(number, &(title, seconds))| ReleaseSong {
                disc: 1,
                number,
                title: title.to_owned(),
                artist: "Air".to_owned(),
                duration_ms: Some(seconds * 1000),
                recording_mbid: None,
                isrc: None,
            });
        self.songs.insert(release.to_owned(), songs.collect());
        self
    }

    pub fn set_down(&self, is_down: bool) {
        *self.is_down.lock().unwrap() = is_down;
    }

    fn answer<T: Send + 'static>(&self, found: Option<T>) -> Answer<'_, Outcome<T>> {
        let answer = if *self.is_down.lock().unwrap() {
            Outcome::AccessError(ProviderError::RateLimited)
        } else {
            found.map_or(Outcome::Empty, Outcome::Results)
        };
        Box::pin(async move {
            while self.is_stuck.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            answer
        })
    }
}

impl Provider for Shelf {
    fn id(&self) -> &'static str {
        self.id
    }

    fn name(&self) -> &'static str {
        self.id
    }
}

impl Discography for Shelf {
    fn uses_mbids(&self) -> bool {
        self.uses_mbids
    }

    /// Finds everybody, as a loose search does.
    fn search_artists<'a>(&'a self, _name: &'a str) -> Answer<'a, Outcome<Vec<FoundArtist>>> {
        let artists: Vec<_> = self.artists.iter().map(|(a, _)| a.clone()).collect();
        self.answer(Some(artists).filter(|list| !list.is_empty()))
    }

    fn artist<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<FoundArtist>> {
        let found = self.artists.iter().find(|(a, _)| a.id == artist_id);
        self.answer(found.map(|(a, _)| a.clone()))
    }

    fn releases<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<Vec<Release>>> {
        let found = self.artists.iter().find(|(a, _)| a.id == artist_id);
        self.answer(found.map(|(_, r)| r.clone()).filter(|r| !r.is_empty()))
    }

    fn songs<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<Vec<ReleaseSong>>> {
        self.answer(self.songs.get(release_id).cloned())
    }

    fn artist_page(&self, artist_id: &str) -> String {
        format!("https://{}.test/{artist_id}", self.id)
    }

    fn artist_id_in(&self, url: &str) -> Option<String> {
        let id = url.strip_prefix(&format!("https://{}.test/", self.id))?;
        Some(id.to_owned())
    }
}

/// Knows the links of each MusicBrainz id.
#[derive(Default)]
pub struct Links(pub HashMap<String, Vec<String>>);

impl Provider for Links {
    fn id(&self) -> &'static str {
        "links"
    }

    fn name(&self) -> &'static str {
        "links"
    }
}

impl ArtistRegistry for Links {
    fn look_up<'a>(&'a self, mbid: &'a str) -> Answer<'a, Outcome<ArtistRecord>> {
        let record = self.0.get(mbid).map(|links| ArtistRecord {
            genres: vec!["downtempo".to_owned()],
            links: links.clone(),
        });
        Box::pin(async move { record.map_or(Outcome::Empty, Outcome::Results) })
    }
}

/// Knows everybody whose links say "wiki", and that Zero 7 sounds like them.
#[derive(Default)]
pub struct Reader {
    pub is_down: Mutex<bool>,
}

impl Provider for Reader {
    fn id(&self) -> &'static str {
        "reader"
    }

    fn name(&self) -> &'static str {
        "reader"
    }
}

impl Biographer for Reader {
    fn about<'a>(&'a self, mbid: &'a str, links: &'a [String]) -> Answer<'a, Outcome<Biography>> {
        let answer = if *self.is_down.lock().unwrap() {
            Outcome::AccessError(ProviderError::RateLimited)
        } else if links.iter().any(|link| link == "wiki") {
            Outcome::Results(Biography {
                text: format!("About {mbid}."),
                url: "https://wiki.test/air".to_owned(),
            })
        } else {
            Outcome::Empty
        };
        Box::pin(async move { answer })
    }
}

impl SimilarArtists for Reader {
    fn similar_to<'a>(
        &'a self,
        _artist: &'a ArtistRef,
        _limit: usize,
    ) -> Answer<'a, Outcome<Vec<SimilarArtist>>> {
        let zero_7 = SimilarArtist {
            name: "Zero 7".to_owned(),
            mbid: Some("mbid-zero".to_owned()),
            score: 1.0,
        };
        Box::pin(async move { Outcome::Results(vec![zero_7]) })
    }
}
