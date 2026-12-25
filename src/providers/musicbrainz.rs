use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{
    Answer, ArtistRecord, ArtistRegistry, Discography, FoundAlbum, FoundArtist, Outcome, Provider,
    ProviderError, RecordingRegistry, Release, ReleaseSong,
};
use crate::rules::discography::ReleaseKind;
use crate::rules::editions::{EditionPreference, choose_editions};

pub const URL: &str = "https://musicbrainz.org/ws/2";
const ID: &str = "musicbrainz";
const JSON: (&str, &str) = ("fmt", "json");
const GENRES: usize = 5;

/// One request a second is allowed.
const MANNERS: Manners = Manners {
    gap: Duration::from_millis(1050),
    rest: Duration::from_secs(4),
    forbidden_means_busy: false,
    trouble,
};

/// A busy MusicBrainz sometimes says so with status 200.
fn trouble(error: &Value) -> Trouble {
    let text = error.as_str().unwrap_or_default().to_lowercase();
    if text.contains("busy") || text.contains("try again") {
        Trouble::Busy
    } else {
        Trouble::Other
    }
}

pub struct MusicBrainz {
    service: Service,
}

#[derive(Deserialize)]
struct Artists {
    artists: Vec<Artist>,
}

#[derive(Deserialize)]
struct Artist {
    id: String,
    name: String,
    #[serde(default)]
    disambiguation: String,
    #[serde(default)]
    genres: Vec<Genre>,
    #[serde(default)]
    relations: Vec<Relation>,
    #[serde(default)]
    aliases: Vec<Alias>,
}

#[derive(Deserialize)]
struct Alias {
    name: String,
}

#[derive(Deserialize)]
struct Named {
    title: String,
    #[serde(default)]
    aliases: Vec<Alias>,
    #[serde(default)]
    releases: Vec<NamedOn>,
}

/// A release, with only the track that is the recording.
#[derive(Deserialize)]
struct NamedOn {
    #[serde(default)]
    media: Vec<NamedMedium>,
}

#[derive(Deserialize)]
struct NamedMedium {
    #[serde(default)]
    tracks: Vec<NamedTrack>,
}

#[derive(Deserialize)]
struct NamedTrack {
    title: String,
}

#[derive(Deserialize)]
struct Genre {
    name: String,
    #[serde(default)]
    count: i64,
}

#[derive(Deserialize)]
struct Relation {
    url: Option<Link>,
    #[serde(default)]
    ended: bool,
}

#[derive(Deserialize)]
struct Link {
    resource: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Groups {
    release_group_count: usize,
    release_groups: Vec<Group>,
}

/// An album, as opposed to the editions of it.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Group {
    id: String,
    title: String,
    primary_type: Option<String>,
    #[serde(default)]
    secondary_types: Vec<String>,
    first_release_date: Option<String>,
    #[serde(default)]
    artist_credit: Vec<CreditedArtist>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct FoundGroups {
    release_groups: Vec<Group>,
}

#[derive(Deserialize)]
struct CreditedArtist {
    artist: ArtistName,
}

#[derive(Deserialize)]
struct ArtistName {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct Editions {
    releases: Vec<Edition>,
}

#[derive(Deserialize)]
struct Edition {
    id: String,
    title: String,
    date: Option<String>,
    status: Option<String>,
    #[serde(default)]
    media: Vec<Medium>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Medium {
    format: Option<String>,
    position: Option<u32>,
    track_count: u32,
    #[serde(default)]
    tracks: Vec<Track>,
}

impl Medium {
    fn is_audio(&self) -> bool {
        let format = self.format.as_deref().unwrap_or_default();
        // "DVD-Audio" is music, and "DVD-Video" is not.
        format == "DVD-Audio"
            || !["DVD", "Blu-ray", "VHS", "LaserDisc", "Video"]
                .iter()
                .any(|video| format.contains(video))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Track {
    position: u32,
    title: String,
    length: Option<u64>,
    #[serde(default)]
    artist_credit: Vec<Credit>,
    recording: Recording,
}

#[derive(Deserialize)]
struct Credit {
    name: String,
    #[serde(default)]
    joinphrase: String,
}

#[derive(Deserialize)]
struct Recording {
    id: String,
    #[serde(default)]
    isrcs: Vec<String>,
}

impl MusicBrainz {
    pub fn new(client: Client, url: &str) -> Self {
        Self {
            service: Service::new(client, url, MANNERS),
        }
    }

    async fn groups(&self, mbid: &str) -> Result<Option<Vec<Release>>, ProviderError> {
        let mut groups: Vec<Group> = Vec::new();
        loop {
            let offset = groups.len().to_string();
            let query = [
                JSON,
                ("artist", mbid),
                ("limit", "100"),
                ("offset", offset.as_str()),
                // As on the website: not what only exists as a bootleg.
                ("release-group-status", "website-default"),
            ];
            let page: Option<Groups> = self.service.get("/release-group", &query).await?;
            let Some(page) = page else {
                return Ok(None);
            };
            let is_empty = page.release_groups.is_empty();
            groups.extend(page.release_groups);
            if groups.len() >= page.release_group_count {
                return Ok(Some(groups.into_iter().map(release).collect()));
            }
            if is_empty {
                return Err(ProviderError::BadResponse("a page is missing".into()));
            }
        }
    }

    /// The songs of the edition to complete.
    async fn songs_of_group(&self, id: &str) -> Result<Option<Vec<ReleaseSong>>, ProviderError> {
        let query = [
            JSON,
            ("release-group", id),
            ("inc", "media"),
            ("limit", "100"),
        ];
        let editions: Option<Editions> = self.service.get("/release", &query).await?;
        let Some(edition) = editions.and_then(|all| best_edition(all.releases)) else {
            return Ok(None);
        };
        let query = [JSON, ("inc", "recordings+isrcs+artist-credits")];
        let edition: Option<Edition> = self
            .service
            .get(&format!("/release/{edition}"), &query)
            .await?;
        Ok(edition.map(songs))
    }
}

/// A group holds a release for each country and pressing. Official ones first,
/// then the same choice as between the editions of any album.
fn best_edition(mut editions: Vec<Edition>) -> Option<String> {
    editions.retain(|edition| audio_tracks(edition) > 0);
    if editions.iter().any(is_official) {
        editions.retain(is_official);
    }
    // The earliest wins among equals.
    editions.sort_by_key(|edition| match edition.date.as_deref() {
        None | Some("") => "9999".to_owned(),
        Some(date) => date.to_owned(),
    });
    let releases: Vec<Release> = editions
        .iter()
        .map(|edition| Release {
            source: ID.into(),
            id: edition.id.clone(),
            title: edition.title.clone(),
            kind: ReleaseKind::Album,
            date: edition.date.clone(),
            tracks: Some(audio_tracks(edition)),
            explicit: None,
            cover_url: None,
            also: Vec::new(),
        })
        .collect();
    let best = choose_editions(&releases, EditionPreference::OneComplete, true);
    Some(editions.swap_remove(*best.first()?).id)
}

fn is_official(edition: &Edition) -> bool {
    edition.status.as_deref() == Some("Official")
}

fn audio_tracks(edition: &Edition) -> u32 {
    let audio = edition.media.iter().filter(|medium| medium.is_audio());
    audio.map(|medium| medium.track_count).sum()
}

fn songs(edition: Edition) -> Vec<ReleaseSong> {
    let media = edition.media.into_iter().filter(Medium::is_audio);
    let tracks = (1..).zip(media).flat_map(|(place, medium)| {
        let disc = medium.position.unwrap_or(place);
        medium.tracks.into_iter().map(move |track| (disc, track))
    });
    tracks
        .map(|(disc, track)| ReleaseSong {
            disc,
            number: track.position,
            title: track.title,
            artist: track
                .artist_credit
                .iter()
                .map(|credit| format!("{}{}", credit.name, credit.joinphrase))
                .collect(),
            duration_ms: track.length.filter(|ms| *ms > 0),
            recording_mbid: Some(track.recording.id),
            isrc: track.recording.isrcs.into_iter().next(),
        })
        .collect()
}

/// Under the first artist, as the app files an album that two made together.
fn found_album(mut group: Group) -> Option<FoundAlbum> {
    let credits = std::mem::take(&mut group.artist_credit);
    let artist = credits.into_iter().next()?.artist;
    Some(FoundAlbum {
        artist_id: artist.id,
        artist: artist.name,
        release: release(group),
        edition: None,
    })
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn release(group: Group) -> Release {
    let kind = ReleaseKind::from_types(
        group.primary_type.as_deref().unwrap_or_default(),
        &group.secondary_types,
    );
    Release {
        source: ID.into(),
        // An address that answers 404 when there is no picture.
        cover_url: Some(format!(
            "https://coverartarchive.org/release-group/{}/front-250",
            group.id
        )),
        id: group.id,
        title: group.title,
        kind,
        date: group.first_release_date.filter(|date| !date.is_empty()),
        tracks: None,
        explicit: None,
        also: group.secondary_types,
    }
}

fn found(artist: Artist) -> FoundArtist {
    FoundArtist {
        id: artist.id,
        name: artist.name,
        image_url: None,
        note: Some(artist.disambiguation).filter(|note| !note.is_empty()),
        weight: 0,
    }
}

fn is_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

impl Provider for MusicBrainz {
    fn id(&self) -> &'static str {
        ID
    }

    fn name(&self) -> &'static str {
        "MusicBrainz"
    }
}

impl Discography for MusicBrainz {
    fn uses_mbids(&self) -> bool {
        true
    }

    fn search_artists<'a>(&'a self, name: &'a str) -> Answer<'a, Outcome<Vec<FoundArtist>>> {
        Box::pin(async move {
            let name = quoted(name);
            let search = format!("artist:{name} OR alias:{name}");
            let query = [JSON, ("query", search.as_str()), ("limit", "10")];
            let list = self.service.get::<Artists>("/artist", &query).await;
            let read = |list: Artists| list.artists.into_iter().map(found).collect();
            Outcome::list(list.map(|list| list.map(read)))
        })
    }

    fn search_albums<'a>(
        &'a self,
        title: &'a str,
        artist: Option<&'a str>,
    ) -> Answer<'a, Outcome<Vec<FoundAlbum>>> {
        Box::pin(async move {
            let search = match artist {
                Some(artist) => {
                    let (title, artist) = (quoted(title), quoted(artist));
                    format!("releasegroup:{title} AND artist:{artist}")
                }
                None => title.to_owned(),
            };
            let mut query = vec![JSON, ("query", search.as_str()), ("limit", "20")];
            if artist.is_none() {
                // Words that a person typed, and not its query language.
                query.push(("dismax", "true"));
            }
            let list = self.service.get("/release-group", &query).await;
            let read = |list: FoundGroups| {
                let groups = list.release_groups.into_iter();
                groups.filter_map(found_album).collect()
            };
            Outcome::list(list.map(|list| list.map(read)))
        })
    }

    fn release<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<FoundAlbum>> {
        Box::pin(async move {
            if !is_id(release_id) {
                return Outcome::Empty;
            }
            let path = format!("/release-group/{release_id}");
            let query = [JSON, ("inc", "artist-credits")];
            let group = self.service.get::<Group>(&path, &query).await;
            group.map(|group| group.and_then(found_album)).into()
        })
    }

    fn artist<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<FoundArtist>> {
        Box::pin(async move {
            if !is_id(artist_id) {
                return Outcome::Empty;
            }
            let path = format!("/artist/{artist_id}");
            let artist = self.service.get(&path, &[JSON]).await;
            artist.map(|artist| artist.map(found)).into()
        })
    }

    fn releases<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<Vec<Release>>> {
        Box::pin(async move {
            if !is_id(artist_id) {
                return Outcome::Empty;
            }
            Outcome::list(self.groups(artist_id).await)
        })
    }

    fn songs<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<Vec<ReleaseSong>>> {
        Box::pin(async move {
            if !is_id(release_id) {
                return Outcome::Empty;
            }
            Outcome::list(self.songs_of_group(release_id).await)
        })
    }

    fn artist_page(&self, artist_id: &str) -> String {
        format!("https://musicbrainz.org/artist/{artist_id}")
    }

    fn artist_id_in(&self, url: &str) -> Option<String> {
        let id = url.strip_prefix("https://musicbrainz.org/artist/")?;
        is_id(id).then(|| id.to_owned())
    }
}

impl ArtistRegistry for MusicBrainz {
    fn look_up<'a>(&'a self, mbid: &'a str) -> Answer<'a, Outcome<ArtistRecord>> {
        Box::pin(async move {
            if !is_id(mbid) {
                return Outcome::Empty;
            }
            let query = [JSON, ("inc", "url-rels+genres+aliases")];
            let artist: Result<Option<Artist>, _> =
                self.service.get(&format!("/artist/{mbid}"), &query).await;
            let read = |mut artist: Artist| {
                artist.genres.sort_by_key(|genre| -genre.count);
                let links = artist.relations.into_iter().filter(|link| !link.ended);
                let own_page = self.artist_page(&artist.id);
                ArtistRecord {
                    genres: artist
                        .genres
                        .into_iter()
                        .take(GENRES)
                        .map(|genre| genre.name)
                        .collect(),
                    links: std::iter::once(own_page)
                        .chain(links.filter_map(|link| Some(link.url?.resource)))
                        .collect(),
                    aliases: artist.aliases.into_iter().map(|alias| alias.name).collect(),
                }
            };
            artist.map(|artist| artist.map(read)).into()
        })
    }
}

impl RecordingRegistry for MusicBrainz {
    fn other_titles<'a>(&'a self, recording_mbid: &'a str) -> Answer<'a, Outcome<Vec<String>>> {
        Box::pin(async move {
            if !is_id(recording_mbid) {
                return Outcome::Empty;
            }
            let path = format!("/recording/{recording_mbid}");
            let query = [JSON, ("inc", "aliases+releases+media")];
            let found: Result<Option<Named>, _> = self.service.get(&path, &query).await;
            Outcome::list(found.map(|found| {
                found.map(|named| {
                    let aliases = named.aliases.into_iter().map(|alias| alias.name);
                    let media = named.releases.into_iter().flat_map(|on| on.media);
                    let tracks = media.flat_map(|medium| medium.tracks);
                    let mut titles: Vec<String> =
                        aliases.chain(tracks.map(|track| track.title)).collect();
                    titles.retain(|title| *title != named.title);
                    titles.sort_unstable();
                    titles.dedup();
                    titles
                })
            }))
        })
    }
}
