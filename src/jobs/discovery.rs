//! Artists that the user may like, worked out once a day.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::contracts::{ArtistRef, ListeningHistory, Outcome, Period};
use crate::db::{Db, DbError};
use crate::library::plays::OwnedSongs;
use crate::library::scan::unix_now;
use crate::providers::Providers;
use crate::rules::discography::name_key;
use crate::rules::recommend::{RECENCY, Seed, rank, weigh};

const KEY: &str = "discovery";
const LOOK: Duration = Duration::from_secs(60 * 60);
const EVERY: i64 = 24 * 60 * 60;
/// After a failure.
const SOONER: i64 = 60 * 60;
/// Similar artists change slowly.
const SIMILAR_FRESH: i64 = 30 * 24 * 60 * 60;
/// The most played artists that count.
const SEEDS: usize = 50;
const SIMILAR: usize = 100;
const SUGGESTIONS: usize = 60;
/// The "because you listen to" shelves, and what is on each.
const SHELVES: usize = 5;
const ON_SHELF: usize = 12;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Discovery {
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub pictures: HashMap<String, String>,
    pub checked_at: i64,
    /// Where the plays come from.
    pub history: String,
    /// What went wrong the last time. The suggestions are then older, or lack
    /// what could not be read.
    pub error: Option<String>,
    pub artists: Vec<Suggestion>,
    pub shelves: Vec<Shelf>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Suggestion {
    pub name: String,
    pub mbid: Option<String>,
    /// Who led to it, and the share of each, the largest first.
    pub because: Vec<(String, f64)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shelf {
    pub seed: String,
    pub artists: Vec<Suggestion>,
}

/// The services that did not answer in this run.
#[derive(Default)]
struct Silent {
    registry: bool,
    similar: bool,
}

type SimilarRow = (String, Option<String>, f64);

pub struct DiscoveryJob {
    db: Db,
    providers: Providers,
    history: Arc<dyn ListeningHistory>,
    busy: Mutex<()>,
}

impl DiscoveryJob {
    pub fn new(db: Db, providers: Providers) -> Arc<Self> {
        let owned = || Arc::new(OwnedSongs::new(db.clone())) as Arc<dyn ListeningHistory>;
        let history = providers.history.clone().unwrap_or_else(owned);
        Arc::new(Self {
            db,
            providers,
            history,
            busy: Mutex::new(()),
        })
    }

    /// The last result, without artists that the user has got or followed
    /// since then.
    pub fn load(c: &Connection) -> rusqlite::Result<Discovery> {
        let mut found = stored(c)?;
        let known: std::collections::HashSet<String> = { known_artists(c)?.into_iter() }
            .map(|name| name_key(&name))
            .collect();
        let is_new = |one: &Suggestion| !known.contains(&name_key(&one.name));
        found.artists.retain(is_new);
        for shelf in &mut found.shelves {
            shelf.artists.retain(is_new);
        }
        found.shelves.retain(|shelf| !shelf.artists.is_empty());
        Ok(found)
    }

    pub fn is_running(&self) -> bool {
        self.busy.try_lock().is_err()
    }

    /// Works it out now, if that is not going on already.
    pub fn start(self: &Arc<Self>) {
        let job = Arc::clone(self);
        tokio::spawn(async move {
            if let Err(error) = job.refresh().await {
                tracing::error!(%error, "could not look for new artists");
            }
        });
    }

    pub async fn run_daily(self: Arc<Self>) {
        let mut every = tokio::time::interval(LOOK);
        loop {
            every.tick().await;
            let last = self.db.read(stored).await.unwrap_or_default();
            // Another history was set up, or the library was empty before.
            let is_other = last.history != self.history.name() || last.artists.is_empty();
            let wait = if last.error.is_some() || is_other {
                SOONER
            } else {
                EVERY
            };
            if last.checked_at + wait <= unix_now() || last.history != self.history.name() {
                self.start();
            }
        }
    }

    pub async fn refresh(&self) -> Result<(), DbError> {
        let Ok(_busy) = self.busy.try_lock() else {
            return Ok(());
        };
        let mut result = self.db.read(stored).await?;
        let is_same = result.history == self.history.name();
        result.checked_at = unix_now();
        result.history = self.history.name().to_owned();
        result.error = None;
        match self.find().await? {
            Ok((artists, shelves, error)) => {
                (result.artists, result.shelves, result.error) = (artists, shelves, error);
            }
            Err(error) => {
                result.error = Some(error);
                // Suggestions from another history would be wrong.
                if !is_same {
                    (result.artists, result.shelves) = (Vec::new(), Vec::new());
                }
            }
        }
        // A partial recommendation result still has artists to illustrate.
        if !result.artists.is_empty() {
            let mut pictures = HashMap::new();
            for one in &result.artists {
                let key = one
                    .mbid
                    .clone()
                    .unwrap_or_else(|| format!("name:{}", one.name));
                if let Some(url) = result.pictures.remove(&key) {
                    pictures.insert(key, url);
                    continue;
                }
                for provider in self
                    .providers
                    .discographies
                    .iter()
                    .filter(|p| p.has_portraits())
                {
                    if let Outcome::Results(found) = provider.search_artists(&one.name).await {
                        let mut same = found
                            .into_iter()
                            .filter(|a| name_key(&a.name) == name_key(&one.name));
                        if let Some(url) = same.next().and_then(|a| a.image_url)
                            && same.next().is_none()
                        {
                            pictures.insert(key, url);
                            break;
                        }
                    }
                }
            }
            result.pictures = pictures;
        }
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO setting (key, value) VALUES (?1, ?2)
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                    [KEY, &serde_json::json!(result).to_string()],
                )
            })
            .await?;
        Ok(())
    }

    /// The suggestions, the shelves, and what could not be read. An error
    /// means that there is nothing to go by.
    async fn find(
        &self,
    ) -> Result<Result<(Vec<Suggestion>, Vec<Shelf>, Option<String>), String>, DbError> {
        let name = self.history.name();
        let failed = |error| Ok(Err(format!("The plays from {name}: {error}")));
        let ever = match self.history.top_artists(Period::AllTime, SEEDS * 2).await {
            Outcome::Results(artists) => artists,
            Outcome::Empty => Vec::new(),
            Outcome::AccessError(error) => return failed(error),
        };
        let lately = match self.history.top_artists(Period::Month, SEEDS).await {
            Outcome::Results(artists) => artists,
            Outcome::Empty => Vec::new(),
            Outcome::AccessError(error) => return failed(error),
        };
        let mbids: HashMap<String, String> = { ever.iter().chain(&lately) }
            .filter_map(|artist| Some((name_key(&artist.name), artist.mbid.clone()?)))
            .collect();
        let plays = |artists: Vec<crate::contracts::PlayedArtist>| -> Vec<(String, u64)> {
            { artists.into_iter() }
                .map(|artist| (artist.name, artist.plays))
                .collect()
        };
        let mut seeds = weigh(&plays(ever), &plays(lately), RECENCY);
        seeds.sort_by(|a, b| b.weight.total_cmp(&a.weight));
        seeds.truncate(SEEDS);

        let mut similar = Vec::with_capacity(seeds.len());
        let mut unread = 0;
        // One that is down is not asked fifty times.
        let mut silent = Silent::default();
        for seed in &seeds {
            let mbid = mbids.get(&name_key(&seed.name)).cloned();
            match self.similar_to(seed, mbid, &mut silent).await? {
                Some(rows) => similar.push(rows),
                None => {
                    unread += 1;
                    similar.push(Vec::new());
                }
            }
        }
        let known = self.db.read(known_artists).await?;
        let error = (unread > 0).then(|| {
            format!(
                "Similar artists of {unread} out of {} could not be read",
                seeds.len()
            )
        });
        let ids: HashMap<String, String> = { similar.iter().flatten() }
            .filter_map(|(name, mbid, _)| Some((name.trim().to_lowercase(), mbid.clone()?)))
            .collect();
        let suggest = |seeds: &[Seed], similar: &[Vec<(String, f64)>], limit| -> Vec<Suggestion> {
            rank(seeds, similar, &known, limit)
                .into_iter()
                .map(|found| {
                    let mut because = found.seeds;
                    because.sort_by(|a, b| b.1.total_cmp(&a.1));
                    because.truncate(4);
                    Suggestion {
                        mbid: ids.get(&found.name.to_lowercase()).cloned(),
                        name: found.name,
                        because,
                    }
                })
                .collect()
        };
        let similar: Vec<Vec<(String, f64)>> = { similar.into_iter() }
            .map(|rows| {
                rows.into_iter()
                    .map(|(name, _, score)| (name, score))
                    .collect()
            })
            .collect();
        let artists = suggest(&seeds, &similar, SUGGESTIONS);
        let shelves = { seeds.iter().zip(&similar) }
            .map(|(seed, similar)| Shelf {
                seed: seed.name.clone(),
                artists: suggest(
                    std::slice::from_ref(seed),
                    std::slice::from_ref(similar),
                    ON_SHELF,
                ),
            })
            .filter(|shelf| !shelf.artists.is_empty())
            .take(SHELVES);
        Ok(Ok((artists, shelves.collect(), error)))
    }

    /// The artists that are similar to a seed. Nothing if that could not be
    /// read, not even in an older form.
    async fn similar_to(
        &self,
        seed: &Seed,
        mbid: Option<String>,
        silent: &mut Silent,
    ) -> Result<Option<Vec<SimilarRow>>, DbError> {
        let key = name_key(&seed.name);
        let of_key = key.clone();
        let (cached, known_mbid) =
            self.db
                .read(move |c| {
                    let cached = c
                    .prepare_cached(
                        "SELECT artists, checked_at, mbid FROM similar_seed WHERE name_key = ?1",
                    )?
                    .query_row([&of_key], |row| {
                        let rows: String = row.get(0)?;
                        let rows: Vec<SimilarRow> = serde_json::from_str(&rows).unwrap_or_default();
                        Ok((rows, row.get::<_, i64>(1)?, row.get::<_, Option<String>>(2)?))
                    })
                    .optional()?;
                    let known: Option<String> = c
                        .prepare_cached(
                            "SELECT mbid FROM artist WHERE name_key = ?1 AND mbid NOT NULL",
                        )?
                        .query_row([&of_key], |row| row.get(0))
                        .optional()?;
                    Ok((cached, known))
                })
                .await?;
        let old = match cached {
            Some((rows, checked_at, _)) if checked_at > unix_now() - SIMILAR_FRESH => {
                return Ok(Some(rows));
            }
            Some((rows, _, mbid)) => Some((rows, mbid)),
            None => None,
        };
        let older = || old.as_ref().map(|(rows, _)| rows.clone());
        let old_mbid = old.as_ref().and_then(|(_, mbid)| mbid.clone());
        let mbid = match mbid.or(known_mbid).or(old_mbid) {
            Some(mbid) => Some(mbid),
            None if silent.registry => return Ok(older()),
            None => match self.look_up(&seed.name).await {
                Ok(mbid) => mbid,
                Err(()) => {
                    silent.registry = true;
                    return Ok(older());
                }
            },
        };
        if mbid.is_some() && silent.similar {
            return Ok(older());
        }
        let rows: Vec<SimilarRow> = if mbid.is_some() {
            let artist = ArtistRef {
                name: seed.name.clone(),
                mbid: mbid.clone(),
            };
            match self.providers.similar.similar_to(&artist, SIMILAR).await {
                Outcome::Results(found) => { found.into_iter() }
                    .map(|one| (one.name, one.mbid, one.score))
                    .collect(),
                Outcome::Empty => Vec::new(),
                Outcome::AccessError(error) => {
                    tracing::warn!(%error, artist = seed.name, "no similar artists");
                    silent.similar = true;
                    return Ok(older());
                }
            }
        } else {
            Vec::new()
        };
        let text = serde_json::json!(rows).to_string();
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO similar_seed (name_key, mbid, artists, checked_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT (name_key) DO UPDATE SET mbid = excluded.mbid,
                         artists = excluded.artists, checked_at = excluded.checked_at",
                    params![key, mbid, text, unix_now()],
                )
            })
            .await?;
        Ok(Some(rows))
    }

    /// The MusicBrainz id of the first artist with exactly this name.
    async fn look_up(&self, name: &str) -> Result<Option<String>, ()> {
        let mut providers = self.providers.discographies.iter();
        let Some(provider) = providers.find(|provider| provider.uses_mbids()) else {
            return Ok(None);
        };
        match provider.search_artists(name).await {
            Outcome::Results(found) => {
                let key = name_key(name);
                let same = found.into_iter().find(|one| name_key(&one.name) == key);
                Ok(same.map(|one| one.id))
            }
            Outcome::Empty => Ok(None),
            Outcome::AccessError(error) => {
                tracing::warn!(%error, artist = name, "no MusicBrainz id");
                Err(())
            }
        }
    }
}

fn stored(c: &Connection) -> rusqlite::Result<Discovery> {
    let text: Option<String> = c
        .prepare_cached("SELECT value FROM setting WHERE key = ?1")?
        .query_row([KEY], |row| row.get(0))
        .optional()?;
    let found = text.and_then(|text| serde_json::from_str(&text).ok());
    Ok(found.unwrap_or_default())
}

/// Artists that are followed or have a file.
fn known_artists(c: &Connection) -> rusqlite::Result<Vec<String>> {
    c.prepare_cached(
        "SELECT name FROM artist WHERE followed = 1 OR EXISTS
             (SELECT 1 FROM album JOIN track ON album_id = album.id
              JOIN file ON file.track_id = track.id WHERE artist_id = artist.id)",
    )?
    .query_map([], |row| row.get(0))?
    .collect()
}
