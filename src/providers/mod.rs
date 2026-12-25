//! The outside services. Nothing outside this folder may name one.
//!
//! Each file is one service. It implements [`Provider`](crate::contracts::Provider)
//! and a trait for each use that it has, all from `src/contracts.rs`. To add a
//! service, write its file and list it in [`Providers::new`].

use std::sync::Arc;

use crate::config::{Config, MediaServerKind};
use crate::contracts::{
    ArtistRegistry, Biographer, Discography, FileSharing, MediaServer, Pictures, RecordingRegistry,
    SimilarArtists, SoundRegistry,
};

pub mod acoustid;
pub mod audiodb;
pub mod deezer;
mod http;
pub mod itunes;
pub mod listenbrainz;
pub mod musicbrainz;
pub mod pictures;
pub mod plex;
pub mod slskd;
pub mod wikipedia;

use acoustid::AcoustId;
use audiodb::AudioDb;
use deezer::Deezer;
use itunes::Itunes;
use listenbrainz::ListenBrainz;
use musicbrainz::MusicBrainz;
use pictures::WebPictures;
use plex::Plex;
use slskd::Slskd;
use wikipedia::Wikipedia;

/// The providers in use.
#[derive(Clone)]
pub struct Providers {
    /// In order of preference. The first that knows an artist is the base of
    /// the discography, and the others fill its gaps.
    pub discographies: Vec<Arc<dyn Discography>>,
    pub registry: Arc<dyn ArtistRegistry>,
    /// Asked in this order until one has a text.
    pub biographers: Vec<Arc<dyn Biographer>>,
    pub similar: Arc<dyn SimilarArtists>,
    pub recordings: Arc<dyn RecordingRegistry>,
    pub pictures: Arc<dyn Pictures>,
    /// These three only exist when the user has set them up.
    pub sharing: Option<Arc<dyn FileSharing>>,
    pub sounds: Option<Arc<dyn SoundRegistry>>,
    pub media_server: Option<Arc<dyn MediaServer>>,
}

impl Providers {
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
        let listenbrainz = Arc::new(ListenBrainz::new(client.clone(), listenbrainz::LABS_URL));
        let sharing = config.slskd.as_ref().map(|settings| {
            let key = settings.api_key.expose();
            Arc::new(Slskd::new(client.clone(), &settings.url, key)) as Arc<dyn FileSharing>
        });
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
        Ok(Self {
            discographies: vec![deezer, itunes, musicbrainz.clone()],
            registry: musicbrainz.clone(),
            biographers: vec![audiodb, wikipedia],
            similar: listenbrainz,
            recordings: musicbrainz,
            pictures: Arc::new(WebPictures::new(client)),
            sharing,
            sounds,
            media_server,
        })
    }
}
