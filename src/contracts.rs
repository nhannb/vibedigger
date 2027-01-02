//! What the app needs from outside services, without naming any of them.
//!
//! Only code in `providers/` may know that a service is ListenBrainz or Plex.
//! The rest of the app holds one of these traits.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;

use serde::{Deserialize, Serialize};

use crate::rules::discography::ReleaseKind;
use crate::rules::search::Offer;
use crate::rules::verify::Recording;

/// An async answer from a provider that was chosen at run time.
pub type Answer<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// What a provider said.
///
/// `Empty` means the provider answered and has nothing, so another one may be
/// asked. `AccessError` means it did not answer. It must be shown as an outage
/// and never as "nothing found".
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome<T> {
    Results(T),
    Empty,
    AccessError(ProviderError),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    #[error("could not reach the service: {0}")]
    Unreachable(String),
    #[error("the service asked for fewer requests")]
    RateLimited,
    #[error("the service refused the key or token")]
    Unauthorized,
    #[error("unexpected answer: {0}")]
    BadResponse(String),
}

/// An outside service, whatever it is used for.
///
/// Each use has a trait of its own that builds on this one, such as
/// [`Discography`] or [`MediaServer`]. A service implements those that it can
/// serve, and the app only ever sees the traits.
pub trait Provider: Send + Sync {
    /// A short id that is stored in the database, so it must never change.
    fn id(&self) -> &'static str;
    /// The name that the user sees.
    fn name(&self) -> &'static str;
}

/// One edition of an album, EP or single, as a provider lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    /// The provider, and the release's id there.
    pub source: String,
    pub id: String,
    pub title: String,
    pub kind: ReleaseKind,
    /// `YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    pub date: Option<String>,
    pub tracks: Option<u32>,
    /// `None` when the provider does not say.
    pub explicit: Option<bool>,
    pub cover_url: Option<String>,
    /// Such as "Live" or "Remix". Empty for a studio release, and always empty
    /// from a provider that does not tell them apart.
    pub also: Vec<String>,
}

/// One song of a release, in the order of the release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseSong {
    pub disc: u32,
    pub number: u32,
    pub title: String,
    pub artist: String,
    pub duration_ms: Option<u64>,
    pub recording_mbid: Option<String>,
    pub isrc: Option<String>,
}

/// An artist as a provider knows them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundArtist {
    /// The id at this provider.
    pub id: String,
    pub name: String,
    pub image_url: Option<String>,
    /// Tells artists of one name apart: a genre, a country, a remark.
    pub note: Option<String>,
    /// How much this provider has of the artist. Among artists of one name,
    /// the largest is nearly always the one that is meant.
    pub weight: u64,
}

/// A release, and the artist it is listed under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FoundAlbum {
    /// The id at this provider.
    pub artist_id: String,
    pub artist: String,
    pub release: Release,
    /// Which pressing it is: medium, country, label and catalog number.
    /// `None` from a provider that does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edition: Option<String>,
}

/// Lists what an artist has released.
///
/// Every list is complete. When only a part could be read, the answer is an
/// `AccessError`.
pub trait Discography: Provider {
    fn has_portraits(&self) -> bool {
        false
    }
    /// Whether its artist ids are MusicBrainz ids, which an [`ArtistRegistry`]
    /// can look up.
    fn uses_mbids(&self) -> bool {
        false
    }
    fn search_artists<'a>(&'a self, name: &'a str) -> Answer<'a, Outcome<Vec<FoundArtist>>>;
    /// Finds releases by title. Without an `artist`, the title can be any words
    /// that a person typed. What it finds can lack details, such as the date.
    fn search_albums<'a>(
        &'a self,
        title: &'a str,
        artist: Option<&'a str>,
    ) -> Answer<'a, Outcome<Vec<FoundAlbum>>>;
    /// Releases with this catalog number, from a provider that knows them.
    fn find_catalog_number<'a>(&'a self, _number: &'a str) -> Answer<'a, Outcome<Vec<FoundAlbum>>> {
        Box::pin(async { Outcome::Empty })
    }
    fn artist<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<FoundArtist>>;
    /// One release with all details.
    fn release<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<FoundAlbum>>;
    fn releases<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<Vec<Release>>>;
    fn songs<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<Vec<ReleaseSong>>>;
    /// Where a person can look at the artist.
    fn artist_page(&self, artist_id: &str) -> String;
    /// The artist's id, if the address is of an artist at this provider.
    fn artist_id_in(&self, url: &str) -> Option<String>;
}

/// Knows an artist by MusicBrainz id, and where else to find them.
pub trait ArtistRegistry: Provider {
    fn look_up<'a>(&'a self, mbid: &'a str) -> Answer<'a, Outcome<ArtistRecord>>;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtistRecord {
    /// The most fitting first.
    pub genres: Vec<String>,
    /// The artist's pages elsewhere, checked by people.
    pub links: Vec<String>,
    /// Other names, such as the one in the artist's own script.
    pub aliases: Vec<String>,
}

/// Knows what a recording is called on each release that has it.
pub trait RecordingRegistry: Provider {
    fn other_titles<'a>(&'a self, recording_mbid: &'a str) -> Answer<'a, Outcome<Vec<String>>>;
}

/// Tells which recordings a sound can be.
pub trait SoundRegistry: Provider {
    /// Whether the keys work.
    fn check(&self) -> Answer<'_, Result<(), ProviderError>>;
    /// The recordings that match a Chromaprint fingerprint, each with its score.
    fn identify<'a>(
        &'a self,
        fingerprint: &'a str,
        seconds: u32,
    ) -> Answer<'a, Outcome<Vec<Recording>>>;
}

/// Has a short clip of many songs, to hear what they are.
pub trait Clips: Provider {
    /// The address of the clip. It can stop working after some minutes, so it
    /// must not be kept.
    fn clip<'a>(&'a self, song: &'a ReleaseSong) -> Answer<'a, Outcome<String>>;
}

/// Fetches the pictures that other providers point to.
pub trait Pictures: Provider {
    fn picture<'a>(&'a self, url: &'a str) -> Answer<'a, Outcome<Vec<u8>>>;
    /// Whether the address is on a picture host of a provider. Nothing else
    /// is fetched.
    fn serves(&self, url: &str) -> bool;
    /// The address of the service's small picture, for cards and rows.
    fn small(&self, url: &str) -> String {
        url.to_owned()
    }
}

/// Finds torrents.
pub trait TorrentSearch: Provider {
    fn check(&self) -> Answer<'_, Result<(), ProviderError>>;
    fn search<'a>(&'a self, text: &'a str) -> Answer<'a, Outcome<Vec<TorrentOffer>>>;
    /// Gets what a download starts with, from an offer's link.
    fn fetch<'a>(&'a self, link: &'a str) -> Answer<'a, Outcome<TorrentSource>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TorrentOffer {
    /// Names it in later searches too.
    pub id: String,
    pub title: String,
    /// The site that lists it.
    pub indexer: String,
    pub size: u64,
    pub seeders: Option<u32>,
    pub hash: Option<String>,
    /// Holds no key.
    pub link: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TorrentSource {
    Magnet(String),
    /// The content of a .torrent file.
    File(Vec<u8>),
}

/// Downloads torrents.
///
/// The user has torrents of their own there. This app gives each of its own a
/// label that no other has, and only a label can name the torrent to change.
pub trait TorrentClient: Provider {
    /// Answers the folder that it saves to, as this app sees it.
    fn check(&self) -> Answer<'_, Result<PathBuf, ProviderError>>;
    /// Whether it has this torrent, whoever added it.
    fn knows<'a>(&'a self, hash: &'a str) -> Answer<'a, Result<bool, ProviderError>>;
    /// Adds a torrent, which gets no files until it is started. They go into a
    /// folder of its own, named after the label. A `BadResponse` means that it
    /// did not take this one.
    fn add<'a>(
        &'a self,
        source: &'a TorrentSource,
        label: &'a str,
    ) -> Answer<'a, Result<(), ProviderError>>;
    fn find<'a>(&'a self, label: &'a str) -> Answer<'a, Outcome<Torrent>>;
    /// `Empty` as long as it does not know them.
    fn files<'a>(&'a self, label: &'a str) -> Answer<'a, Outcome<Vec<TorrentFile>>>;
    /// Says for these files whether to download them.
    fn choose<'a>(
        &'a self,
        label: &'a str,
        files: &'a [usize],
        is_wanted: bool,
    ) -> Answer<'a, Result<(), ProviderError>>;
    fn start<'a>(&'a self, label: &'a str) -> Answer<'a, Result<(), ProviderError>>;
    /// Removes it with the files that it downloaded.
    fn remove<'a>(&'a self, label: &'a str) -> Answer<'a, Result<(), ProviderError>>;
}

#[derive(Debug, Clone, PartialEq)]
pub struct Torrent {
    pub state: TorrentState,
    /// How many times it has sent what it received. Infinite when too large
    /// to tell.
    pub ratio: f64,
    /// Where its files can be, as this app sees them.
    pub folders: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TorrentState {
    /// It is being checked or moved, or its files are not known yet.
    Preparing,
    Stopped,
    Running,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TorrentFile {
    pub place: usize,
    /// Relative to the torrent's folder.
    pub path: String,
    pub size: u64,
    pub done: u64,
    pub is_wanted: bool,
}

impl<T> Outcome<Vec<T>> {
    /// A list, where no items means that there is nothing.
    pub fn list(answer: Result<Option<Vec<T>>, ProviderError>) -> Self {
        match answer {
            Ok(Some(items)) if !items.is_empty() => Self::Results(items),
            Ok(_) => Self::Empty,
            Err(error) => Self::AccessError(error),
        }
    }
}

impl<T> From<Result<Option<T>, ProviderError>> for Outcome<T> {
    fn from(answer: Result<Option<T>, ProviderError>) -> Self {
        match answer {
            Ok(Some(value)) => Self::Results(value),
            Ok(None) => Self::Empty,
            Err(error) => Self::AccessError(error),
        }
    }
}

/// Tells who an artist is.
pub trait Biographer: Provider {
    /// `links` are the artist's pages elsewhere, from an [`ArtistRecord`].
    fn about<'a>(&'a self, mbid: &'a str, links: &'a [String]) -> Answer<'a, Outcome<Biography>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Biography {
    /// Plain text, with a line break between paragraphs.
    pub text: String,
    /// Where it can be read in full, which must be shown with the text.
    pub url: String,
}

/// Knows the words of songs.
pub trait LyricsSource: Provider {
    /// Only lyrics that surely belong to the song.
    fn lyrics<'a>(&'a self, song: &'a Singing) -> Answer<'a, Outcome<Lyrics>>;
}

/// A song whose lyrics are wanted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Singing {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// Of the user's file, which the times must fit.
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lyrics {
    /// In the LRC format: each line starts with its time.
    Timed(String),
    Plain(String),
    /// The song has none.
    Instrumental,
}

/// Where the user's listening history is kept.
pub trait ListeningHistory: Provider {
    /// The most played artists of the period, most played first.
    fn top_artists(&self, period: Period, limit: usize) -> Answer<'_, Outcome<Vec<PlayedArtist>>>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Period {
    Month,
    Year,
    AllTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayedArtist {
    pub name: String,
    pub mbid: Option<String>,
    pub plays: u64,
}

/// Which artists sound like a given one.
pub trait SimilarArtists: Provider {
    /// Similar artists, most similar first.
    fn similar_to<'a>(
        &'a self,
        artist: &'a ArtistRef,
        limit: usize,
    ) -> Answer<'a, Outcome<Vec<SimilarArtist>>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtistRef {
    pub name: String,
    pub mbid: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SimilarArtist {
    pub name: String,
    pub mbid: Option<String>,
    /// From 0 to 1, where 1 is the most similar.
    pub score: f64,
}

/// A local snapshot. Only the issuing server understands the saved identity.
pub struct Playlist {
    pub name: String,
    pub remote: Option<String>,
    pub paths: Vec<LibraryPath>,
}

pub enum Published {
    /// Save the new identity before any more changes.
    Created(String),
    Synced,
}

/// The program that plays the music.
///
/// It is told about changes and is never asked before one: an import must
/// succeed while it is switched off.
pub trait MediaServer: Provider {
    fn publish<'a>(&'a self, _list: &'a Playlist) -> Answer<'a, Result<Published, ProviderError>> {
        Box::pin(async {
            Err(ProviderError::BadResponse(
                "Playlist publishing unavailable".into(),
            ))
        })
    }
    fn check(&self) -> Answer<'_, Result<(), ProviderError>>;
    /// Files inside these library folders were added, replaced or removed.
    fn folders_changed<'a>(
        &'a self,
        folders: &'a [LibraryPath],
    ) -> Answer<'a, Result<(), ProviderError>>;
}

/// Finds files that other people share, and fetches one at a time.
///
/// The user may use the same program by hand, so only searches and transfers
/// whose id this app holds may be stopped or removed.
pub trait FileSharing: Provider {
    fn check(&self) -> Answer<'_, Result<(), ProviderError>>;
    /// Searches and waits for the results. The caller chooses the id, a UUID,
    /// so that a search can still be removed after a restart.
    fn search<'a>(&'a self, id: &'a str, text: &'a str) -> Answer<'a, Outcome<Vec<Offer>>>;
    fn drop_search<'a>(&'a self, id: &'a str) -> Answer<'a, Result<(), ProviderError>>;
    /// Asks for a file. Answers its transfer id, if the service tells it.
    fn request<'a>(
        &'a self,
        user: &'a str,
        path: &'a str,
        size: u64,
    ) -> Answer<'a, Result<Option<String>, ProviderError>>;
    /// The transfer of this file that is running, or that was asked for at
    /// or after the given time.
    fn find_transfer<'a>(
        &'a self,
        user: &'a str,
        path: &'a str,
        since: i64,
    ) -> Answer<'a, Outcome<Transfer>>;
    fn transfer<'a>(&'a self, user: &'a str, id: &'a str) -> Answer<'a, Outcome<Transfer>>;
    /// Stops it if it is running, and takes it off the service's list.
    fn drop_transfer<'a>(
        &'a self,
        user: &'a str,
        id: &'a str,
    ) -> Answer<'a, Result<(), ProviderError>>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub id: String,
    pub state: TransferState,
    /// Bytes that have arrived.
    pub done: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferState {
    /// Waiting, with the place in the other side's queue if it is known.
    Waiting(Option<u32>),
    Running,
    Finished,
    Failed(String),
}

/// A path inside the music folder, relative to it, with `/` between its parts.
///
/// Each container can see the music folder at another place, so the database
/// and the contracts only ever hold this form.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LibraryPath(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("{0} is not inside {1}")]
    Outside(PathBuf, PathBuf),
    #[error("{0} is not a plain relative path")]
    NotRelative(PathBuf),
    #[error("{0} is not valid UTF-8")]
    NotUtf8(PathBuf),
}

impl LibraryPath {
    /// Accepts only plain parts, so a stored path can never leave the folder.
    pub fn new(path: impl AsRef<Path>) -> Result<Self, PathError> {
        let path = path.as_ref();
        let mut parts = Vec::new();
        for part in path.components() {
            let Component::Normal(part) = part else {
                return Err(PathError::NotRelative(path.to_owned()));
            };
            let part = part
                .to_str()
                .ok_or_else(|| PathError::NotUtf8(path.to_owned()))?;
            parts.push(part);
        }
        Ok(Self(parts.join("/")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LibraryPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One shared folder, as this app sees it and as another container sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathMapping {
    pub ours: PathBuf,
    pub theirs: PathBuf,
}

impl PathMapping {
    /// Their full path to our full path.
    pub fn to_ours(&self, theirs: impl AsRef<Path>) -> Result<PathBuf, PathError> {
        swap_root(theirs.as_ref(), &self.theirs, &self.ours)
    }

    /// Our full path to their full path.
    pub fn to_theirs(&self, ours: impl AsRef<Path>) -> Result<PathBuf, PathError> {
        swap_root(ours.as_ref(), &self.ours, &self.theirs)
    }
}

fn swap_root(path: &Path, from: &Path, to: &Path) -> Result<PathBuf, PathError> {
    let rest = path
        .strip_prefix(from)
        .map_err(|_| PathError::Outside(path.to_owned(), from.to_owned()))?;
    Ok(to.join(LibraryPath::new(rest)?.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_paths_cannot_leave_the_folder() {
        let path = LibraryPath::new("Sigur Rós/1999 - Ágætis byrjun/01.flac").unwrap();
        assert_eq!(path.as_str(), "Sigur Rós/1999 - Ágætis byrjun/01.flac");
        for bad in ["/etc/passwd", "../other", "a/../../b"] {
            assert!(LibraryPath::new(bad).is_err(), "{bad} was accepted");
        }
    }

    #[test]
    fn mapping_goes_both_ways_and_respects_whole_folder_names() {
        let mapping = PathMapping {
            ours: "/data/downloads".into(),
            theirs: "/app/downloads".into(),
        };
        let ours = mapping.to_ours("/app/downloads/Album/01.flac").unwrap();
        assert_eq!(ours, Path::new("/data/downloads/Album/01.flac"));
        assert_eq!(
            mapping.to_theirs(&ours).unwrap(),
            Path::new("/app/downloads/Album/01.flac")
        );
        assert!(mapping.to_ours("/app/downloads-old/01.flac").is_err());
        assert!(mapping.to_ours("/app/downloads/../secret").is_err());
    }

    /// Stands in for any history service, to show the trait works when the
    /// provider is only known at run time.
    struct FakeHistory(Outcome<Vec<PlayedArtist>>);

    impl Provider for FakeHistory {
        fn id(&self) -> &'static str {
            "fake"
        }

        fn name(&self) -> &'static str {
            "Fake"
        }
    }

    impl ListeningHistory for FakeHistory {
        fn top_artists(&self, _: Period, _: usize) -> Answer<'_, Outcome<Vec<PlayedArtist>>> {
            Box::pin(async { self.0.clone() })
        }
    }

    #[tokio::test]
    async fn an_outage_is_not_an_empty_history() {
        let providers: Vec<Box<dyn ListeningHistory>> = vec![
            Box::new(FakeHistory(Outcome::Empty)),
            Box::new(FakeHistory(Outcome::AccessError(
                ProviderError::RateLimited,
            ))),
        ];
        let mut answers = Vec::new();
        for provider in &providers {
            answers.push(provider.top_artists(Period::Month, 10).await);
        }
        assert_ne!(answers[0], answers[1]);
    }
}
