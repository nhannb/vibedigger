//! ListenBrainz: what a user plays, and artists that the same people play.

use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;

use super::http::{Manners, Service, Trouble, path_part};
use crate::contracts::{
    Answer, ArtistRef, ListeningHistory, Outcome, Period, PlayedArtist, Provider, ProviderError,
    SimilarArtist, SimilarArtists,
};

pub const URL: &str = "https://api.listenbrainz.org";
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

/// The plays of one user. Their server counts them once a day.
pub struct Plays {
    api: Service,
    user: String,
}

#[derive(Deserialize)]
struct Counted {
    payload: Payload,
}

#[derive(Deserialize)]
struct Payload {
    artists: Vec<Played>,
}

#[derive(Deserialize)]
struct Played {
    artist_name: String,
    artist_mbid: Option<String>,
    /// More than one for a song by several artists together.
    #[serde(default)]
    artist_mbids: Option<Vec<String>>,
    listen_count: u64,
}

impl Plays {
    pub fn new(client: Client, url: &str, user: &str, token: Option<&str>) -> Self {
        let mut api = Service::new(client, url, MANNERS);
        if let Some(token) = token {
            api = api.with_header("authorization", &format!("Token {token}"));
        }
        Self {
            api,
            user: user.to_owned(),
        }
    }
}

impl Provider for Plays {
    fn id(&self) -> &'static str {
        "listenbrainz"
    }

    fn name(&self) -> &'static str {
        "ListenBrainz"
    }
}

impl ListeningHistory for Plays {
    fn top_artists(&self, period: Period, limit: usize) -> Answer<'_, Outcome<Vec<PlayedArtist>>> {
        Box::pin(async move {
            let range = match period {
                Period::Month => "month",
                Period::Year => "year",
                Period::AllTime => "all_time",
            };
            let path = format!("/1/stats/user/{}/artists", path_part(&self.user));
            let count = limit.min(100).to_string();
            let query = [("range", range), ("count", count.as_str())];
            // Nothing at all while they have not counted this user's plays.
            let answer: Result<Option<Option<Counted>>, _> = self.api.get(&path, &query).await;
            let counted = match answer {
                Ok(Some(counted)) => counted,
                Ok(None) => {
                    let text = format!("there is no user named {}", self.user);
                    return Outcome::AccessError(ProviderError::BadResponse(text));
                }
                Err(error) => return Outcome::AccessError(error),
            };
            let artists = counted.map(|counted| {
                let artists = counted.payload.artists.into_iter().map(|one| {
                    let only = one.artist_mbids.filter(|ids| ids.len() == 1);
                    let only = only.and_then(|mut ids| ids.pop());
                    PlayedArtist {
                        name: one.artist_name,
                        mbid: one.artist_mbid.or(only),
                        plays: one.listen_count,
                    }
                });
                artists.collect()
            });
            Outcome::list(Ok(artists))
        })
    }
}
