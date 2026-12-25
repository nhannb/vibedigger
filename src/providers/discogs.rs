//! Discogs: which pressing a release is, for the Import page. It knows labels,
//! catalog numbers, media and countries, which the other services leave out.
//! It is asked about releases only, never for what an artist has released.

use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;

use super::http::{Manners, Service, Trouble, path_part};
use crate::contracts::{
    Answer, Discography, FoundAlbum, FoundArtist, Outcome, Provider, Release, ReleaseSong,
};
use crate::rules::discography::ReleaseKind;

pub const URL: &str = "https://api.discogs.com";
const ID: &str = "discogs";

/// It allows 60 requests a minute with a token.
const MANNERS: Manners = Manners {
    gap: Duration::from_millis(1100),
    rest: Duration::from_secs(60),
    forbidden_means_busy: false,
    trouble: |_| Trouble::Other,
};

pub struct Discogs {
    service: Service,
}

#[derive(Deserialize)]
struct Page {
    results: Vec<Hit>,
}

#[derive(Deserialize)]
struct Hit {
    id: u64,
    /// "Artist - Title".
    title: String,
    year: Option<String>,
    country: Option<String>,
    #[serde(default)]
    format: Vec<String>,
    #[serde(default)]
    label: Vec<String>,
    catno: Option<String>,
}

#[derive(Deserialize)]
struct Full {
    id: u64,
    title: String,
    #[serde(default)]
    artists: Vec<Artist>,
    released: Option<String>,
    year: Option<u32>,
    country: Option<String>,
    #[serde(default)]
    formats: Vec<Format>,
    #[serde(default)]
    labels: Vec<Label>,
    #[serde(default)]
    images: Vec<Image>,
    #[serde(default)]
    tracklist: Vec<Track>,
}

#[derive(Deserialize)]
struct Artist {
    #[serde(default)]
    id: u64,
    name: String,
}

#[derive(Deserialize)]
struct Format {
    name: String,
    #[serde(default)]
    descriptions: Vec<String>,
}

#[derive(Deserialize)]
struct Label {
    name: String,
    catno: Option<String>,
}

#[derive(Deserialize)]
struct Image {
    uri: Option<String>,
}

#[derive(Deserialize)]
struct Track {
    #[serde(default)]
    position: String,
    #[serde(rename = "type_", default)]
    kind: String,
    title: String,
    #[serde(default)]
    duration: String,
    #[serde(default)]
    artists: Vec<Artist>,
}

/// "Air (2)" is the second Air that Discogs knows.
fn plain(name: &str) -> String {
    let name = name.trim();
    match name.rsplit_once(" (") {
        Some((start, number))
            if number
                .strip_suffix(')')
                .is_some_and(|n| n.parse::<u32>().is_ok()) =>
        {
            start.to_owned()
        }
        _ => name.to_owned(),
    }
}

/// Such as "Vinyl, LP · France · Virgin V 2848".
fn edition(
    media: &str,
    country: Option<&str>,
    label: &str,
    number: Option<&str>,
) -> Option<String> {
    let number = number.filter(|n| !n.eq_ignore_ascii_case("none"));
    let label = [Some(label), number]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let parts = [media, country.unwrap_or_default(), &label];
    let parts: Vec<&str> = parts.into_iter().filter(|part| !part.is_empty()).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn release(id: u64, title: String, date: Option<String>, cover: Option<String>) -> Release {
    Release {
        source: ID.into(),
        id: id.to_string(),
        title,
        kind: ReleaseKind::Album,
        date,
        tracks: None,
        explicit: None,
        cover_url: cover,
        also: Vec::new(),
    }
}

fn hit(hit: Hit) -> FoundAlbum {
    let (artist, title) = match hit.title.split_once(" - ") {
        Some((artist, title)) => (plain(artist.trim_end_matches('*')), title.to_owned()),
        None => (String::new(), hit.title),
    };
    let edition = edition(
        &hit.format.join(", "),
        hit.country.as_deref(),
        hit.label.first().map_or("", String::as_str),
        hit.catno.as_deref(),
    );
    FoundAlbum {
        // A search does not say; the whole release does.
        artist_id: String::new(),
        artist,
        release: release(hit.id, title, hit.year, None),
        edition,
    }
}

/// The disc and number in "2-05" or "2.5". Other positions, such as "A1" on
/// vinyl, are counted through.
fn place(position: &str) -> Option<(u32, u32)> {
    let (disc, number) = position.split_once(['-', '.'])?;
    let disc = disc.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    Some((disc.parse().ok()?, number.parse().ok()?))
}

fn milliseconds(duration: &str) -> Option<u64> {
    let mut seconds = 0u64;
    for part in duration.split(':') {
        seconds = seconds * 60 + part.parse::<u64>().ok()?;
    }
    (seconds > 0).then_some(seconds * 1000)
}

fn songs(full: Full) -> Vec<ReleaseSong> {
    let of_album = full.artists.first().map(|a| plain(&a.name));
    let tracks = full.tracklist.into_iter();
    let mut last = 0;
    tracks
        .filter(|track| track.kind.is_empty() || track.kind == "track")
        .map(|track| {
            let (disc, number) = place(&track.position).unwrap_or((1, last + 1));
            last = number;
            let artist = track.artists.first().map(|a| plain(&a.name));
            ReleaseSong {
                disc,
                number,
                title: track.title,
                artist: artist.or_else(|| of_album.clone()).unwrap_or_default(),
                duration_ms: milliseconds(&track.duration),
                recording_mbid: None,
                isrc: None,
            }
        })
        .collect()
}

fn found_album(full: Full) -> Option<FoundAlbum> {
    let artist = full.artists.first()?;
    let media = full.formats.iter().flat_map(|format| {
        std::iter::once(format.name.as_str()).chain(format.descriptions.iter().map(String::as_str))
    });
    let label = full.labels.first();
    let edition = edition(
        &media.collect::<Vec<_>>().join(", "),
        full.country.as_deref(),
        label.map_or("", |label| label.name.as_str()),
        label.and_then(|label| label.catno.as_deref()),
    );
    // "1998-01-00" is a month without a day.
    let date = full.released.map(|date| date.replace("-00", ""));
    let date = date.or_else(|| full.year.filter(|&y| y > 0).map(|y| y.to_string()));
    let cover = full.images.into_iter().find_map(|image| image.uri);
    let cover = cover.filter(|url| url.starts_with("https://"));
    let count = songs_of(&full.tracklist);
    let mut release = release(full.id, full.title, date, cover);
    release.tracks = count;
    Some(FoundAlbum {
        artist_id: artist.id.to_string(),
        artist: plain(&artist.name),
        release,
        edition,
    })
}

fn songs_of(tracks: &[Track]) -> Option<u32> {
    let tracks = tracks.iter();
    let songs = tracks.filter(|track| track.kind.is_empty() || track.kind == "track");
    u32::try_from(songs.count()).ok().filter(|&n| n > 0)
}

fn is_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

impl Discogs {
    pub fn new(client: Client, url: &str, token: &str) -> Self {
        let header = format!("Discogs token={token}");
        Self {
            service: Service::new(client, url, MANNERS).with_header("authorization", &header),
        }
    }

    async fn find(&self, query: &[(&str, &str)]) -> Outcome<Vec<FoundAlbum>> {
        let mut all = vec![("type", "release"), ("per_page", "20")];
        all.extend_from_slice(query);
        let page = self.service.get::<Page>("/database/search", &all).await;
        Outcome::list(page.map(|page| page.map(|page| page.results.into_iter().map(hit).collect())))
    }

    async fn full(&self, id: &str) -> Result<Option<Full>, crate::contracts::ProviderError> {
        if !is_id(id) {
            return Ok(None);
        }
        let path = format!("/releases/{}", path_part(id));
        self.service.get(&path, &[]).await
    }
}

impl Provider for Discogs {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "Discogs"
    }
}

impl Discography for Discogs {
    fn search_artists<'a>(&'a self, _: &'a str) -> Answer<'a, Outcome<Vec<FoundArtist>>> {
        Box::pin(async { Outcome::Empty })
    }

    fn search_albums<'a>(
        &'a self,
        title: &'a str,
        artist: Option<&'a str>,
    ) -> Answer<'a, Outcome<Vec<FoundAlbum>>> {
        Box::pin(async move {
            match artist {
                Some(artist) => {
                    self.find(&[("release_title", title), ("artist", artist)])
                        .await
                }
                None => self.find(&[("q", title)]).await,
            }
        })
    }

    fn find_catalog_number<'a>(&'a self, number: &'a str) -> Answer<'a, Outcome<Vec<FoundAlbum>>> {
        Box::pin(async move { self.find(&[("catno", number)]).await })
    }

    fn release<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<FoundAlbum>> {
        Box::pin(async move {
            let full = self.full(release_id).await;
            full.map(|full| full.and_then(found_album)).into()
        })
    }

    fn artist<'a>(&'a self, _: &'a str) -> Answer<'a, Outcome<FoundArtist>> {
        Box::pin(async { Outcome::Empty })
    }

    fn releases<'a>(&'a self, _: &'a str) -> Answer<'a, Outcome<Vec<Release>>> {
        Box::pin(async { Outcome::Empty })
    }

    fn songs<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<Vec<ReleaseSong>>> {
        Box::pin(async move {
            let full = self.full(release_id).await;
            Outcome::list(full.map(|full| full.map(songs)))
        })
    }

    fn artist_page(&self, artist_id: &str) -> String {
        format!("https://www.discogs.com/artist/{artist_id}")
    }

    fn artist_id_in(&self, _: &str) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_names_positions_and_lengths() {
        assert_eq!(plain("Air (2)"), "Air");
        assert_eq!(plain("Low (Live)"), "Low (Live)");
        assert_eq!(place("2-05"), Some((2, 5)));
        assert_eq!(place("A1"), None);
        assert_eq!(milliseconds("1:02:03"), Some(3_723_000));
        assert_eq!(milliseconds(""), None);
        assert_eq!(
            edition("Vinyl, LP", Some("France"), "Virgin", Some("V 2848")).as_deref(),
            Some("Vinyl, LP · France · Virgin V 2848")
        );
        assert_eq!(edition("", None, "", Some("none")), None);
    }
}
