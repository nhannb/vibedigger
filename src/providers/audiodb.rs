//! TheAudioDB: biographies.

use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{Answer, Biographer, Biography, Outcome, Provider};

/// "123" is the key that they publish for everybody.
pub const URL: &str = "https://www.theaudiodb.com/api/v1/json/123";
const NAME: &str = "TheAudioDB";

/// 30 requests a minute are free. After that it wants a minute's rest.
const MANNERS: Manners = Manners {
    gap: Duration::from_secs(2),
    rest: Duration::from_secs(60),
    forbidden_means_busy: false,
    trouble: |_| Trouble::Other,
};

pub struct AudioDb {
    service: Service,
}

#[derive(Deserialize)]
struct Artists {
    /// `null` for an unknown artist.
    artists: Option<Vec<Artist>>,
}

#[derive(Deserialize)]
struct Artist {
    #[serde(rename = "idArtist")]
    id: String,
    /// The English text. It used to be under the second name.
    #[serde(rename = "strBiography")]
    biography: Option<String>,
    #[serde(rename = "strBiographyEN")]
    old_biography: Option<String>,
}

impl AudioDb {
    pub fn new(client: Client, url: &str) -> Self {
        Self {
            service: Service::new(client, url, MANNERS),
        }
    }
}

impl Provider for AudioDb {
    fn id(&self) -> &'static str {
        "audiodb"
    }

    fn name(&self) -> &'static str {
        NAME
    }
}

impl Biographer for AudioDb {
    fn about<'a>(&'a self, mbid: &'a str, _links: &'a [String]) -> Answer<'a, Outcome<Biography>> {
        Box::pin(async move {
            let found = self.service.get("/artist-mb.php", &[("i", mbid)]).await;
            let read = |found: Artists| {
                let artist = found.artists?.into_iter().next()?;
                let text = artist.biography.or(artist.old_biography)?.trim().to_owned();
                (!text.is_empty()).then(|| Biography {
                    text,
                    url: format!("https://www.theaudiodb.com/artist/{}", artist.id),
                })
            };
            found.map(|found| found.and_then(read)).into()
        })
    }
}
