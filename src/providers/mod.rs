//! The outside services. Nothing outside this folder may name one.
//!
//! Each file is one service. It implements [`Provider`](crate::contracts::Provider)
//! and a trait for each use that it has, all from `src/contracts.rs`. To add a
//! service, write its file and list it in [`Providers::new`].

use std::sync::Arc;

use crate::config::Metadata;
use crate::contracts::{ArtistRegistry, Biographer, Discography, SimilarArtists};

pub mod audiodb;
pub mod deezer;
mod http;
pub mod itunes;
pub mod listenbrainz;
pub mod musicbrainz;
pub mod wikipedia;

use audiodb::AudioDb;
use deezer::Deezer;
use itunes::Itunes;
use listenbrainz::ListenBrainz;
use musicbrainz::MusicBrainz;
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
}

impl Providers {
    pub fn new(settings: &Metadata) -> anyhow::Result<Self> {
        let client = http::client(settings.contact.as_deref())?;
        let deezer = Arc::new(Deezer::new(client.clone(), deezer::URL));
        let itunes = Arc::new(Itunes::new(client.clone(), itunes::URL, &settings.country));
        // One for both uses, so that together they keep to its one request a second.
        let musicbrainz = Arc::new(MusicBrainz::new(client.clone(), musicbrainz::URL));
        let audiodb = Arc::new(AudioDb::new(client.clone(), audiodb::URL));
        let (articles, items) = (wikipedia::URL, wikipedia::WIKIDATA_URL);
        let wikipedia = Arc::new(Wikipedia::new(client.clone(), articles, items));
        let listenbrainz = Arc::new(ListenBrainz::new(client, listenbrainz::LABS_URL));
        Ok(Self {
            discographies: vec![deezer, itunes, musicbrainz.clone()],
            registry: musicbrainz,
            biographers: vec![audiodb, wikipedia],
            similar: listenbrainz,
        })
    }
}
