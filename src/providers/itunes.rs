use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{
    Answer, Discography, FoundAlbum, FoundArtist, Outcome, Provider, ProviderError, Release,
    ReleaseSong,
};
use crate::rules::discography::ReleaseKind;

pub const URL: &str = "https://itunes.apple.com";
const ID: &str = "itunes";
/// The most that Apple returns. There are no further pages.
const LIMIT: &str = "200";

/// Apple allows about 20 requests a minute.
const MANNERS: Manners = Manners {
    gap: Duration::from_secs(3),
    rest: Duration::from_secs(60),
    forbidden_means_busy: true,
    trouble: |_: &Value| Trouble::Other,
};

/// Stores to try when the user's own has nothing. Much music is only sold in
/// some countries.
const OTHER_STORES: [&str; 4] = ["US", "GB", "DE", "JP"];

pub struct Itunes {
    service: Service,
    country: String,
}

#[derive(Deserialize)]
struct List {
    results: Vec<Item>,
}

/// An artist, an album or a song. One list can hold all three.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    wrapper_type: Option<String>,
    kind: Option<String>,
    artist_id: Option<u64>,
    artist_name: Option<String>,
    primary_genre_name: Option<String>,
    collection_id: Option<u64>,
    collection_name: Option<String>,
    collection_type: Option<String>,
    collection_explicitness: Option<String>,
    artwork_url100: Option<String>,
    release_date: Option<String>,
    track_count: Option<u32>,
    track_name: Option<String>,
    track_number: Option<u32>,
    disc_number: Option<u32>,
    track_time_millis: Option<u64>,
}

impl Itunes {
    pub fn new(client: Client, url: &str, country: &str) -> Self {
        Self {
            service: Service::new(client, url, MANNERS),
            country: country.to_uppercase(),
        }
    }

    /// What belongs to an id, from the first store that has any.
    async fn look_up<T>(
        &self,
        id: &str,
        entity: &str,
        read: fn(Item) -> Option<T>,
    ) -> Result<Option<Vec<T>>, ProviderError> {
        let others = OTHER_STORES.iter().filter(|store| **store != self.country);
        for store in std::iter::once(&self.country.as_str()).chain(others) {
            let mut query = vec![("id", id), ("country", store), ("limit", LIMIT)];
            if !entity.is_empty() {
                query.push(("entity", entity));
            }
            let list = self.service.get::<List>("/lookup", &query).await?;
            let items = list.into_iter().flat_map(|list| list.results);
            let found: Vec<T> = items.filter_map(read).collect();
            if !found.is_empty() {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }
}

fn artist(item: Item) -> Option<FoundArtist> {
    if item.wrapper_type.as_deref() != Some("artist") {
        return None;
    }
    Some(FoundArtist {
        id: item.artist_id?.to_string(),
        name: item.artist_name?,
        image_url: None,
        note: item.primary_genre_name,
        weight: 0,
    })
}

fn found_album(item: Item) -> Option<FoundAlbum> {
    Some(FoundAlbum {
        artist_id: item.artist_id?.to_string(),
        artist: item.artist_name.clone()?,
        release: release(item)?,
        edition: None,
    })
}

fn release(item: Item) -> Option<Release> {
    if item.wrapper_type.as_deref() != Some("collection") {
        return None;
    }
    let name = item.collection_name?;
    let kind = ReleaseKind::from_itunes(
        &name,
        item.collection_type.as_deref().unwrap_or_default(),
        item.track_count.unwrap_or(0),
        0,
    );
    let title = [" - Single", " - EP"]
        .iter()
        .find_map(|ending| name.strip_suffix(ending))
        .unwrap_or(&name);
    Some(Release {
        source: ID.into(),
        id: item.collection_id?.to_string(),
        title: title.to_owned(),
        kind,
        date: item
            .release_date
            .map(|date| date.chars().take(10).collect()),
        tracks: item.track_count.filter(|n| *n > 0),
        explicit: match item.collection_explicitness.as_deref() {
            Some("explicit") => Some(true),
            Some("notExplicit" | "cleaned") => Some(false),
            _ => None,
        },
        cover_url: item
            .artwork_url100
            .map(|url| url.replace("100x100bb", "300x300bb")),
        also: Vec::new(),
    })
}

fn song(item: Item) -> Option<ReleaseSong> {
    // An album can also hold videos.
    if item.kind.as_deref() != Some("song") {
        return None;
    }
    Some(ReleaseSong {
        disc: item.disc_number.unwrap_or(1),
        number: item.track_number?,
        title: item.track_name?,
        artist: item.artist_name?,
        duration_ms: item.track_time_millis.filter(|ms| *ms > 0),
        recording_mbid: None,
        isrc: None,
    })
}

impl Provider for Itunes {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "iTunes"
    }
}

impl Discography for Itunes {
    fn search_artists<'a>(&'a self, name: &'a str) -> Answer<'a, Outcome<Vec<FoundArtist>>> {
        Box::pin(async move {
            let query = [
                ("term", name),
                ("country", self.country.as_str()),
                ("media", "music"),
                ("entity", "musicArtist"),
                ("limit", "10"),
            ];
            let list = self.service.get::<List>("/search", &query).await;
            let read = |list: List| list.results.into_iter().filter_map(artist).collect();
            Outcome::list(list.map(|list| list.map(read)))
        })
    }

    fn search_albums<'a>(
        &'a self,
        title: &'a str,
        artist: Option<&'a str>,
    ) -> Answer<'a, Outcome<Vec<FoundAlbum>>> {
        Box::pin(async move {
            let text = format!("{} {title}", artist.unwrap_or_default());
            let query = [
                ("term", text.trim()),
                ("country", self.country.as_str()),
                ("media", "music"),
                ("entity", "album"),
                ("limit", "20"),
            ];
            let list = self.service.get::<List>("/search", &query).await;
            let read = |list: List| list.results.into_iter().filter_map(found_album).collect();
            Outcome::list(list.map(|list| list.map(read)))
        })
    }

    fn release<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<FoundAlbum>> {
        Box::pin(async move {
            let found = self.look_up(release_id, "", found_album).await;
            found
                .map(|list| list.and_then(|mut list| list.pop()))
                .into()
        })
    }

    fn artist<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<FoundArtist>> {
        Box::pin(async move {
            let found = self.look_up(artist_id, "", artist).await;
            found
                .map(|list| list.and_then(|mut list| list.pop()))
                .into()
        })
    }

    fn releases<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<Vec<Release>>> {
        Box::pin(async move { Outcome::list(self.look_up(artist_id, "album", release).await) })
    }

    fn songs<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<Vec<ReleaseSong>>> {
        Box::pin(async move {
            let mut songs = self.look_up(release_id, "song", song).await;
            if let Ok(Some(songs)) = &mut songs {
                songs.sort_by_key(|song| (song.disc, song.number));
            }
            Outcome::list(songs)
        })
    }

    fn artist_page(&self, artist_id: &str) -> String {
        let country = self.country.to_lowercase();
        format!("https://music.apple.com/{country}/artist/{artist_id}")
    }

    fn artist_id_in(&self, url: &str) -> Option<String> {
        if !["https://music.apple.com/", "https://itunes.apple.com/"]
            .iter()
            .any(|site| url.starts_with(site))
        {
            return None;
        }
        let id = url.split_once("/artist/")?.1.split(['?', '#']).next()?;
        let id = id.trim_end_matches('/').rsplit('/').next()?;
        let id = id.strip_prefix("id").unwrap_or(id);
        (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then(|| id.to_owned())
    }
}
