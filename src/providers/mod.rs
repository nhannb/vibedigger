//! The outside services. Nothing outside this folder may name one.
//!
//! Each file is one service. It implements [`Provider`](crate::contracts::Provider)
//! and a trait for each use that it has, all from `src/contracts.rs`. To add a
//! service, write its file and list it in [`Providers::new`].

use std::sync::Arc;

use anyhow::Context;

use crate::config::{Config, ListeningKind, MediaServerKind, Secret};
use crate::contracts::{
    ArtistRegistry, Biographer, Clips, Discography, FileSharing, ListeningHistory, LyricsSource,
    MediaServer, Pictures, RecordingRegistry, SimilarArtists, SoundRegistry, TorrentClient,
    TorrentSearch,
};

pub mod acoustid;
pub mod audiodb;
pub mod deezer;
pub mod discogs;
mod http;
pub mod itunes;
pub mod listenbrainz;
pub mod lrclib;
pub mod musicbrainz;
pub mod pictures;
pub mod plex;
pub mod prowlarr;
pub mod qbittorrent;
pub mod slskd;
pub mod wikipedia;

use acoustid::AcoustId;
use audiodb::AudioDb;
use deezer::Deezer;
use discogs::Discogs;
use itunes::Itunes;
use listenbrainz::{ListenBrainz, Plays};
use lrclib::Lrclib;
use musicbrainz::MusicBrainz;
use pictures::WebPictures;
use plex::Plex;
use prowlarr::Prowlarr;
use qbittorrent::QBittorrent;
use slskd::Slskd;
use wikipedia::Wikipedia;

/// Finds torrents, and downloads them. One is of no use without the other.
#[derive(Clone)]
pub struct Torrents {
    pub search: Arc<dyn TorrentSearch>,
    pub client: Arc<dyn TorrentClient>,
}

/// The providers in use.
#[derive(Clone)]
pub struct Providers {
    /// In order of preference. The first that knows an artist is the base of
    /// the discography, and the others fill its gaps.
    pub discographies: Vec<Arc<dyn Discography>>,
    /// Asked about releases that are imported, and nothing else.
    pub editions: Vec<Arc<dyn Discography>>,
    pub registry: Arc<dyn ArtistRegistry>,
    /// Asked in this order until one has a text.
    pub biographers: Vec<Arc<dyn Biographer>>,
    pub similar: Arc<dyn SimilarArtists>,
    pub recordings: Arc<dyn RecordingRegistry>,
    pub pictures: Arc<dyn Pictures>,
    pub clips: Arc<dyn Clips>,
    /// Asked in this order until one has the song.
    pub lyrics: Vec<Arc<dyn LyricsSource>>,
    /// These four only exist when the user has set them up.
    pub sharing: Option<Arc<dyn FileSharing>>,
    /// Asked for songs that nobody shares.
    pub torrents: Option<Torrents>,
    pub sounds: Option<Arc<dyn SoundRegistry>>,
    pub media_server: Option<Arc<dyn MediaServer>>,
    /// Without one, the songs in the library say what the user likes.
    pub history: Option<Arc<dyn ListeningHistory>>,
}

impl Providers {
    /// Everybody who can say what a release is.
    pub fn catalogues(&self) -> impl Iterator<Item = &Arc<dyn Discography>> {
        self.discographies.iter().chain(&self.editions)
    }

    pub fn new(config: &Config) -> anyhow::Result<Self> {
        let settings = &config.metadata;
        let client = http::client(settings.contact.as_deref())?;
        let deezer = Arc::new(Deezer::new(client.clone(), deezer::URL));
        let itunes = Arc::new(Itunes::new(client.clone(), itunes::URL, &settings.country));
        // One for both uses, so that together they keep to its one request a second.
        let musicbrainz = Arc::new(MusicBrainz::new(client.clone(), musicbrainz::URL));
        let audiodb = Arc::new(AudioDb::new(client.clone(), audiodb::URL));
        let (articles, items) = (wikipedia::URL, wikipedia::WIKIDATA_URL);
        let wikipedia = Arc::new(Wikipedia::new(client.clone(), articles, items));
        let labs = listenbrainz::LABS_URL;
        let listenbrainz = Arc::new(ListenBrainz::new(client.clone(), labs));
        let listening = &config.listening;
        let history = match listening.provider {
            ListeningKind::Owned => None,
            ListeningKind::ListenBrainz => {
                let user = listening.user.as_deref();
                let user = user.context("listening.user is missing: whose plays should count?")?;
                let token = listening.token.as_ref().map(Secret::expose);
                let plays = Plays::new(client.clone(), listenbrainz::URL, user, token);
                Some(Arc::new(plays) as Arc<dyn ListeningHistory>)
            }
        };
        let sharing = config.slskd.as_ref().map(|settings| {
            let key = settings.api_key.expose();
            Arc::new(Slskd::new(client.clone(), &settings.url, key)) as Arc<dyn FileSharing>
        });
        let torrents = match (&config.prowlarr, &config.qbittorrent) {
            (Some(search), Some(client)) => {
                let http = http::patient_client()?;
                let key = search.api_key.expose();
                let login = client.login()?;
                let (category, folders) = (&client.category, client.mapping());
                Some(Torrents {
                    search: Arc::new(Prowlarr::new(http.clone(), &search.url, key)),
                    client: Arc::new(QBittorrent::new(
                        http,
                        &client.url,
                        login,
                        category,
                        folders,
                    )),
                })
            }
            (None, None) => None,
            _ => anyhow::bail!("torrents need both [prowlarr] and [qbittorrent]"),
        };
        let sounds = config.acoustid.as_ref().map(|keys| {
            let (app, user) = (keys.app_key.expose(), keys.user_key.expose());
            let service = AcoustId::new(client.clone(), acoustid::URL, app, user);
            Arc::new(service) as Arc<dyn SoundRegistry>
        });
        let media_server = config.media_server.as_ref().map(|settings| {
            let (url, token) = (&settings.url, settings.token.expose());
            match settings.provider {
                MediaServerKind::Plex => {
                    let plex = Plex::new(client.clone(), url, token, config.music_mapping());
                    Arc::new(plex) as Arc<dyn MediaServer>
                }
            }
        });
        let editions = config.discogs.iter().map(|settings| {
            let token = settings.token.expose();
            Arc::new(Discogs::new(client.clone(), discogs::URL, token)) as Arc<dyn Discography>
        });
        let editions = editions.collect();
        Ok(Self {
            discographies: vec![deezer.clone(), itunes, musicbrainz.clone()],
            editions,
            registry: musicbrainz.clone(),
            biographers: vec![audiodb, wikipedia],
            similar: listenbrainz,
            recordings: musicbrainz,
            lyrics: vec![Arc::new(Lrclib::new(client.clone(), lrclib::URL))],
            pictures: Arc::new(WebPictures::new(client)),
            clips: deezer,
            sharing,
            torrents,
            sounds,
            media_server,
            history,
        })
    }
}
