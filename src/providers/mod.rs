//! The outside services. Nothing outside this folder may name one.
//!
//! Each file is one service. It implements [`Provider`](crate::contracts::Provider)
//! and a trait for each use that it has, all from `src/contracts.rs`. To add a
//! service, write its file and list it in [`Providers::new`].

use std::sync::Arc;

use crate::config::Metadata;
use crate::contracts::{ArtistRegistry, Discography};

pub mod deezer;
mod http;
pub mod itunes;
pub mod musicbrainz;

use deezer::Deezer;
use itunes::Itunes;
use musicbrainz::MusicBrainz;

/// The providers in use.
#[derive(Clone)]
pub struct Providers {
    /// In order of preference. The first that knows an artist is the base of
    /// the discography, and the others fill its gaps.
    pub discographies: Vec<Arc<dyn Discography>>,
    pub registry: Arc<dyn ArtistRegistry>,
}

impl Providers {
    pub fn new(settings: &Metadata) -> anyhow::Result<Self> {
        let client = http::client(settings.contact.as_deref())?;
        let deezer = Arc::new(Deezer::new(client.clone(), deezer::URL));
        let itunes = Arc::new(Itunes::new(client.clone(), itunes::URL, &settings.country));
        // One for both uses, so that together they keep to its one request a second.
        let musicbrainz = Arc::new(MusicBrainz::new(client, musicbrainz::URL));
        Ok(Self {
            discographies: vec![deezer, itunes, musicbrainz.clone()],
            registry: musicbrainz,
        })
    }
}
