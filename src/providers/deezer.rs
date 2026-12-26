use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{
    Answer, Clips, Discography, FoundAlbum, FoundArtist, Outcome, Provider, ProviderError, Release,
    ReleaseSong,
};
use crate::rules::discography::ReleaseKind;
use crate::rules::matching;

pub const URL: &str = "https://api.deezer.com";
const ID: &str = "deezer";
const PAGE: usize = 100;

/// Deezer publishes no limit. People report 50 requests in 5 seconds, and
/// SoulSync uses 40 of them.
const MANNERS: Manners = Manners {
    gap: Duration::from_millis(125),
    rest: Duration::from_secs(5),
    forbidden_means_busy: false,
    trouble,
};

/// Deezer sends every error with status 200, a used-up quota too.
fn trouble(error: &Value) -> Trouble {
    match error["code"].as_i64() {
        Some(4 | 700) => Trouble::Busy,
        Some(800) => Trouble::NotFound,
        _ => Trouble::Other,
    }
}

pub struct Deezer {
    service: Service,
}

#[derive(Deserialize)]
struct List<T> {
    data: Vec<T>,
    /// The address of the next page, if there is one.
    next: Option<String>,
}

#[derive(Deserialize)]
struct Artist {
    id: u64,
    name: String,
    picture_big: Option<String>,
    nb_album: Option<u64>,
}

#[derive(Deserialize)]
struct Album {
    id: u64,
    title: String,
    release_date: Option<String>,
    record_type: Option<String>,
    /// Missing from an artist's list of albums.
    nb_tracks: Option<u32>,
    explicit_lyrics: Option<bool>,
    cover_big: Option<String>,
    /// Missing from an artist's list of albums.
    artist: Option<AlbumArtist>,
}

#[derive(Deserialize)]
struct AlbumArtist {
    id: u64,
    name: String,
}

#[derive(Deserialize)]
struct Song {
    title: String,
    /// In seconds.
    duration: Option<u64>,
    track_position: Option<u32>,
    disk_number: Option<u32>,
    isrc: Option<String>,
    /// The address of 30 seconds of it. Empty for some songs.
    preview: Option<String>,
    artist: SongArtist,
}

#[derive(Deserialize)]
struct SongArtist {
    name: String,
}

impl Deezer {
    pub fn new(client: Client, url: &str) -> Self {
        Self {
            service: Service::new(client, url, MANNERS),
        }
    }

    /// Reads every page, or fails.
    async fn all<T: DeserializeOwned>(
        &self,
        path: String,
    ) -> Result<Option<Vec<T>>, ProviderError> {
        let (limit, mut items) = (PAGE.to_string(), Vec::new());
        loop {
            let from = items.len().to_string();
            let query = [("limit", limit.as_str()), ("index", from.as_str())];
            let Some(page) = self.service.get::<List<T>>(&path, &query).await? else {
                return if items.is_empty() {
                    Ok(None)
                } else {
                    Err(ProviderError::BadResponse("a page is missing".into()))
                };
            };
            let is_last = page.next.is_none() || page.data.is_empty();
            items.extend(page.data);
            if is_last {
                return Ok(Some(items));
            }
        }
    }
}

/// Deezer reads the digits at the start of any id and answers for that
/// number, so an id from another service would find a stranger.
fn is_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

fn found(artist: Artist) -> FoundArtist {
    FoundArtist {
        id: artist.id.to_string(),
        name: artist.name,
        image_url: artist.picture_big,
        note: artist.nb_album.map(|n| format!("{n} releases")),
        weight: artist.nb_album.unwrap_or(0),
    }
}

fn found_album(mut album: Album) -> Option<FoundAlbum> {
    let artist = album.artist.take()?;
    Some(FoundAlbum {
        artist_id: artist.id.to_string(),
        artist: artist.name,
        release: release(album),
        edition: None,
    })
}

fn release(album: Album) -> Release {
    Release {
        source: ID.into(),
        id: album.id.to_string(),
        title: album.title,
        kind: match album.record_type.as_deref() {
            Some("single") => ReleaseKind::Single,
            Some("ep") => ReleaseKind::Ep,
            Some("compile" | "compilation") => ReleaseKind::Compilation,
            _ => ReleaseKind::Album,
        },
        date: album.release_date.filter(|date| !date.starts_with("0000")),
        tracks: album.nb_tracks.filter(|n| *n > 0),
        explicit: album.explicit_lyrics,
        cover_url: album.cover_big,
        also: Vec::new(),
    }
}

fn read_song(place: u32, song: Song) -> ReleaseSong {
    ReleaseSong {
        disc: song.disk_number.unwrap_or(1),
        number: song.track_position.unwrap_or(place),
        title: song.title,
        artist: song.artist.name,
        duration_ms: song.duration.filter(|s| *s > 0).map(|s| s * 1000),
        recording_mbid: None,
        isrc: song.isrc.filter(|isrc| !isrc.is_empty()),
    }
}

fn clip_of(song: &Song) -> Option<String> {
    let clip = song.preview.clone();
    clip.filter(|url| url.starts_with("https://"))
}

impl Clips for Deezer {
    fn clip<'a>(&'a self, song: &'a ReleaseSong) -> Answer<'a, Outcome<String>> {
        Box::pin(async move {
            // The code names the recording, so there is nothing to compare.
            let code = song.isrc.as_deref().unwrap_or_default();
            if code.len() == 12 && code.bytes().all(|b| b.is_ascii_alphanumeric()) {
                let path = format!("/track/isrc:{code}");
                match self.service.get::<Song>(&path, &[]).await {
                    Ok(found) => {
                        if let Some(clip) = found.as_ref().and_then(clip_of) {
                            return Outcome::Results(clip);
                        }
                    }
                    Err(error) => return Outcome::AccessError(error),
                }
            }
            let text = format!("{} {}", song.artist, song.title);
            let query = [("q", text.as_str()), ("limit", "20")];
            let found = match self
                .service
                .get::<List<Song>>("/search/track", &query)
                .await
            {
                Ok(found) => found.map(|list| list.data).unwrap_or_default(),
                Err(error) => return Outcome::AccessError(error),
            };
            let with_clip = found
                .into_iter()
                .filter_map(|one| Some((clip_of(&one)?, one)));
            let (mut clips, songs): (Vec<_>, Vec<_>) = with_clip
                .map(|(clip, one)| (clip, read_song(0, one)))
                .unzip();
            let place = matching::find(song, &songs);
            Ok(place.map(|place| clips.swap_remove(place))).into()
        })
    }
}

impl Provider for Deezer {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Deezer"
    }
}

impl Discography for Deezer {
    fn has_portraits(&self) -> bool {
        true
    }
    fn search_artists<'a>(&'a self, name: &'a str) -> Answer<'a, Outcome<Vec<FoundArtist>>> {
        Box::pin(async move {
            let query = [("q", name), ("limit", "10")];
            let list = self.service.get::<List<Artist>>("/search/artist", &query);
            let found = |list: List<Artist>| list.data.into_iter().map(found).collect();
            Outcome::list(list.await.map(|list| list.map(found)))
        })
    }

    fn search_albums<'a>(
        &'a self,
        title: &'a str,
        artist: Option<&'a str>,
    ) -> Answer<'a, Outcome<Vec<FoundAlbum>>> {
        Box::pin(async move {
            let text = format!("{} {title}", artist.unwrap_or_default());
            let query = [("q", text.trim()), ("limit", "20")];
            let list = self.service.get::<List<Album>>("/search/album", &query);
            let found = |list: List<Album>| list.data.into_iter().filter_map(found_album).collect();
            Outcome::list(list.await.map(|list| list.map(found)))
        })
    }

    fn release<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<FoundAlbum>> {
        Box::pin(async move {
            if !is_id(release_id) {
                return Outcome::Empty;
            }
            let path = format!("/album/{release_id}");
            let album = self.service.get::<Album>(&path, &[]).await;
            album.map(|album| album.and_then(found_album)).into()
        })
    }

    fn artist<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<FoundArtist>> {
        Box::pin(async move {
            if !is_id(artist_id) {
                return Outcome::Empty;
            }
            let artist = self.service.get(&format!("/artist/{artist_id}"), &[]).await;
            artist.map(|artist| artist.map(found)).into()
        })
    }

    fn releases<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<Vec<Release>>> {
        Box::pin(async move {
            if !is_id(artist_id) {
                return Outcome::Empty;
            }
            let albums = self.all::<Album>(format!("/artist/{artist_id}/albums"));
            let releases = |all: Vec<Album>| all.into_iter().map(release).collect();
            Outcome::list(albums.await.map(|all| all.map(releases)))
        })
    }

    fn songs<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<Vec<ReleaseSong>>> {
        Box::pin(async move {
            if !is_id(release_id) {
                return Outcome::Empty;
            }
            let songs = self.all::<Song>(format!("/album/{release_id}/tracks"));
            let read = |all: Vec<Song>| {
                (1..)
                    .zip(all)
                    .map(|(place, song)| read_song(place, song))
                    .collect()
            };
            Outcome::list(songs.await.map(|all| all.map(read)))
        })
    }

    fn artist_page(&self, artist_id: &str) -> String {
        format!("https://www.deezer.com/artist/{artist_id}")
    }

    fn artist_id_in(&self, url: &str) -> Option<String> {
        let (site, rest) = url.split_once("deezer.com/")?;
        let id = rest.rsplit_once("artist/")?.1;
        let id = id.split(['?', '/', '#']).next()?;
        (site.starts_with("http") && is_id(id)).then(|| id.to_owned())
    }
}
