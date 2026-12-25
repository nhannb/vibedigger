//! ListenBrainz: artists that the same people play.

use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{Answer, ArtistRef, Outcome, Provider, SimilarArtist, SimilarArtists};

/// An experiment of theirs, which may change without notice.
pub const LABS_URL: &str = "https://labs.api.listenbrainz.org";
/// The one that SoulSync uses.
const ALGORITHM: &str =
    "session_based_days_7500_session_300_contribution_5_threshold_10_limit_100_filter_True_skip_30";

const MANNERS: Manners = Manners {
    gap: Duration::from_millis(350),
    rest: Duration::from_secs(10),
    forbidden_means_busy: false,
    trouble: |_| Trouble::Other,
};

pub struct ListenBrainz {
    labs: Service,
}

#[derive(Deserialize)]
struct Row {
    artist_mbid: Option<String>,
    name: String,
    score: f64,
}

impl ListenBrainz {
    pub fn new(client: Client, labs_url: &str) -> Self {
        Self {
            labs: Service::new(client, labs_url, MANNERS),
        }
    }
}

impl Provider for ListenBrainz {
    fn id(&self) -> &'static str {
        "listenbrainz"
    }

    fn name(&self) -> &'static str {
        "ListenBrainz"
    }
}

impl SimilarArtists for ListenBrainz {
    fn similar_to<'a>(
        &'a self,
        artist: &'a ArtistRef,
        limit: usize,
    ) -> Answer<'a, Outcome<Vec<SimilarArtist>>> {
        Box::pin(async move {
            let Some(mbid) = artist.mbid.as_deref() else {
                return Outcome::Empty;
            };
            let query = [("artist_mbids", mbid), ("algorithm", ALGORITHM)];
            let rows = self.labs.get("/similar-artists/json", &query).await;
            let read = |mut rows: Vec<Row>| {
                rows.retain(|row| row.score > 0.0 && row.artist_mbid.as_deref() != Some(mbid));
                rows.sort_by(|a, b| b.score.total_cmp(&a.score));
                rows.truncate(limit);
                let top = rows.first().map_or(1.0, |row| row.score);
                let artists = rows.into_iter().map(|row| SimilarArtist {
                    name: row.name,
                    mbid: row.artist_mbid,
                    score: row.score / top,
                });
                artists.collect()
            };
            Outcome::list(rows.map(|rows| rows.map(read)))
        })
    }
}
