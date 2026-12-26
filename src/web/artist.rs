//! An artist's page: what they released, and how much of it is here.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{App, Failure};
use crate::contracts::{Discography, FoundArtist, Outcome, Release};
use crate::db::DbError;
use crate::library::catalogue::{self, Row};
use crate::library::index::find_or_add_artist;
use crate::rules::discography::{ReleaseKind, best_card, sort_newest_first};

/// Similar artists on the page.
const SIMILAR: i64 = 20;

#[derive(Serialize)]
pub struct ArtistPage {
    id: i64,
    name: String,
    image_url: Option<String>,
    genres: Vec<String>,
    followed: bool,
    /// The releases are being read right now.
    reading: bool,
    checked_at: Option<i64>,
    error: Option<String>,
    about: Option<About>,
    /// The most similar first.
    similar: Vec<Similar>,
    sources: Vec<Source>,
    albums: Vec<Card>,
}

#[derive(Serialize)]
struct About {
    text: String,
    source: String,
    url: String,
}

#[derive(Serialize)]
struct Similar {
    name: String,
    mbid: Option<String>,
    /// If the library knows the artist.
    id: Option<i64>,
}

/// Who the artist is at one provider.
#[derive(Serialize)]
struct Source {
    id: &'static str,
    name: &'static str,
    /// The list is the base, and the others fill its gaps.
    is_base: bool,
    /// Empty when the artist is not known there.
    page_url: Option<String>,
    /// `linked`, `name` or `user`. Empty when nothing was found yet.
    basis: Option<String>,
}

/// One album with all its editions.
#[derive(Serialize)]
struct Card {
    /// The edition to complete.
    id: i64,
    title: String,
    kind: ReleaseKind,
    release_date: Option<String>,
    cover_url: Option<String>,
    /// Such as "Live". Empty for a studio release.
    also: Vec<String>,
    /// The provider that lists it. Empty for what only the folder has.
    source: Option<&'static str>,
    editions: usize,
    /// The title of the edition to complete, if it is another one.
    edition: Option<String>,
    songs: Option<u32>,
    owned: u32,
    /// Missing here, but owned on another album.
    elsewhere: u32,
}

/// How many songs of an edition are here.
#[derive(Default, Clone, Copy)]
struct Owned {
    here: u32,
    elsewhere: u32,
}

struct Stored {
    name: String,
    image_url: Option<String>,
    genres: Option<String>,
    followed: bool,
    checked_at: Option<i64>,
    error: Option<String>,
    base: Option<String>,
    about: Option<About>,
    similar: Vec<Similar>,
    matches: HashMap<String, (Option<String>, String)>,
    rows: Vec<Row>,
    owned: HashMap<i64, Owned>,
}

pub async fn page(
    State(app): State<App>,
    Path(id): Path<i64>,
) -> Result<Json<ArtistPage>, Failure> {
    // Asked first: a job that ends in between is then only seen a moment later.
    let reading = app.discography.is_running(id);
    let stored = app.db.read(move |c| load(c, id)).await?;
    let stored = stored.ok_or(Failure::NotFound)?;
    let providers = &app.discography.providers().discographies;
    let sources = providers.iter().map(|provider| {
        let found = stored.matches.get(provider.id());
        Source {
            id: provider.id(),
            name: provider.name(),
            is_base: stored.base.as_deref() == Some(provider.id()),
            page_url: found.and_then(|(id, _)| Some(provider.artist_page(id.as_ref()?))),
            basis: found.map(|(_, basis)| basis.clone()),
        }
    });
    Ok(Json(ArtistPage {
        id,
        image_url: stored.image_url,
        genres: stored
            .genres
            .as_deref()
            .map(catalogue::list)
            .unwrap_or_default(),
        followed: stored.followed,
        reading,
        checked_at: stored.checked_at,
        error: stored.error,
        about: stored.about,
        similar: stored.similar,
        sources: sources.collect(),
        albums: cards(stored.rows, &stored.owned, providers),
        name: stored.name,
    }))
}

fn load(c: &Connection, id: i64) -> rusqlite::Result<Option<Stored>> {
    let stored = c
        .prepare_cached(
            "SELECT name, image_url, genres, followed, releases_checked_at, releases_error,
                    releases_source, about, about_source, about_url
             FROM artist WHERE id = ?1",
        )?
        .query_row([id], |row| {
            Ok(Stored {
                name: row.get(0)?,
                image_url: row.get(1)?,
                genres: row.get(2)?,
                followed: row.get(3)?,
                checked_at: row.get(4)?,
                error: row.get(5)?,
                base: row.get(6)?,
                about: match row.get(7)? {
                    Some(text) => Some(About {
                        text,
                        source: row.get(8)?,
                        url: row.get(9)?,
                    }),
                    None => None,
                },
                similar: Vec::new(),
                matches: HashMap::new(),
                rows: Vec::new(),
                owned: HashMap::new(),
            })
        })
        .optional()?;
    let Some(mut stored) = stored else {
        return Ok(None);
    };
    stored.matches = c
        .prepare_cached("SELECT source, source_id, basis FROM artist_match WHERE artist_id = ?1")?
        .query_map([id], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?
        .collect::<rusqlite::Result<_>>()?;
    stored.similar = c
        .prepare_cached(
            "SELECT name, mbid, coalesce(
                 (SELECT id FROM artist WHERE artist.mbid = similar_artist.mbid),
                 (SELECT id FROM artist WHERE artist.name_key = similar_artist.name_key
                  AND (artist.mbid IS NULL OR similar_artist.mbid IS NULL)))
             FROM similar_artist WHERE artist_id = ?1 ORDER BY place LIMIT ?2",
        )?
        .query_map([id, SIMILAR], |row| {
            Ok(Similar {
                name: row.get(0)?,
                mbid: row.get(1)?,
                id: row.get(2)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    stored.rows = catalogue::albums(c, id)?;
    // A song counts as here if any edition of the album has it.
    stored.owned = c
        .prepare_cached(
            "WITH song AS (
                 SELECT track.id, track.song_id, album.id AS album_id, album.family_id
                 FROM track JOIN album ON album.id = album_id WHERE artist_id = ?1),
             owned AS (
                 SELECT song.id, song_id, family_id FROM song
                 JOIN file ON file.track_id = song.id WHERE missing_since IS NULL)
             SELECT album_id, sum(here), sum(NOT here AND elsewhere) FROM (
                 SELECT album_id,
                        song.id IN (SELECT id FROM owned)
                        OR EXISTS (SELECT 1 FROM owned WHERE owned.song_id = song.song_id
                                   AND owned.family_id = song.family_id) AS here,
                        coalesce(song.song_id IN (SELECT song_id FROM owned
                                                  WHERE song_id IS NOT NULL), 0) AS elsewhere
                 FROM song)
             GROUP BY album_id",
        )?
        .query_map([id], |row| {
            let (here, elsewhere) = (row.get(1)?, row.get(2)?);
            Ok((row.get(0)?, Owned { here, elsewhere }))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Some(stored))
}

fn cards(
    rows: Vec<Row>,
    owned: &HashMap<i64, Owned>,
    providers: &[Arc<dyn Discography>],
) -> Vec<Card> {
    let mut families: BTreeMap<i64, Vec<Row>> = BTreeMap::new();
    for row in rows {
        families
            .entry(row.family.unwrap_or(row.id))
            .or_default()
            .push(row);
    }
    let mut cards = HashMap::new();
    let mut order = Vec::new();
    for (family, rows) in families {
        let releases: Vec<Release> = rows.iter().map(|row| row.release.clone()).collect();
        let Some(shown) = best_card(&releases).map(|i| &rows[i].release) else {
            continue;
        };
        let target = rows.iter().find(|row| row.is_target).unwrap_or(&rows[0]);
        let edition = &target.release;
        let mut count = owned.get(&target.id).copied().unwrap_or_default();
        if !target.songs_checked {
            // Its songs are not known yet, so count what any edition has.
            let here = rows.iter().filter_map(|row| Some(owned.get(&row.id)?.here));
            count.here = here.max().unwrap_or(0);
        }
        // The album came out with its first edition, whichever is shown.
        let dates = releases.iter().filter_map(|release| release.date.clone());
        let date = dates.filter(|date| !date.is_empty()).min();
        // The id leads back to the card.
        order.push(Release {
            id: family.to_string(),
            date: date.clone(),
            ..shown.clone()
        });
        let source = providers.iter().find(|p| p.id() == shown.source);
        let card = Card {
            id: target.id,
            title: shown.title.clone(),
            kind: shown.kind,
            release_date: date,
            cover_url: shown
                .cover_url
                .clone()
                .or_else(|| edition.cover_url.clone())
                .or_else(|| rows.iter().find_map(|row| row.release.cover_url.clone())),
            also: shown.also.clone(),
            source: source.map(|p| p.name()),
            editions: rows.len(),
            edition: (edition.title != shown.title).then(|| edition.title.clone()),
            songs: edition.tracks,
            owned: count.here,
            elsewhere: count.elsewhere,
        };
        cards.insert(family.to_string(), card);
    }
    sort_newest_first(&mut order);
    order
        .iter()
        .filter_map(|one| cards.remove(&one.id))
        .collect()
}

#[derive(Deserialize)]
pub struct NewArtist {
    name: String,
    mbid: Option<String>,
}

#[derive(Serialize)]
pub struct Added {
    id: i64,
}

/// Makes a page for an artist who may have no files. Nothing is followed yet.
pub async fn add(
    State(app): State<App>,
    Json(artist): Json<NewArtist>,
) -> Result<Json<Added>, Failure> {
    let id = app
        .db
        .write(move |tx| find_or_add_artist(tx, &artist.name, artist.mbid.as_deref()));
    Ok(Json(Added { id: id.await? }))
}

#[derive(Deserialize)]
pub struct ReadQuery {
    #[serde(default)]
    even_if_fresh: bool,
}

/// Reads the artist's releases in the background, if that is due.
pub async fn read_releases(
    State(app): State<App>,
    Path(id): Path<i64>,
    Query(query): Query<ReadQuery>,
) -> Result<StatusCode, Failure> {
    app.discography.start(id, query.even_if_fresh).await?;
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
pub struct Follow {
    followed: bool,
}

pub async fn follow(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(follow): Json<Follow>,
) -> Result<StatusCode, Failure> {
    let changed = app.db.write(move |tx| {
        tx.execute(
            "UPDATE artist SET followed = ?2 WHERE id = ?1",
            params![id, follow.followed],
        )
    });
    found(changed.await?)
}

fn found(changed: usize) -> Result<StatusCode, Failure> {
    if changed == 0 {
        Err(Failure::NotFound)
    } else {
        Ok(StatusCode::NO_CONTENT)
    }
}

#[derive(Deserialize)]
pub struct CandidateQuery {
    source: String,
    search: String,
}

#[derive(Serialize)]
pub struct Candidate {
    #[serde(flatten)]
    artist: FoundArtist,
    page_url: String,
}

/// The artists at one provider that the user can pick from.
pub async fn candidates(
    State(app): State<App>,
    Path(_id): Path<i64>,
    Query(query): Query<CandidateQuery>,
) -> Result<Json<Vec<Candidate>>, Failure> {
    let provider = provider(&app, &query.source)?;
    let artists = match provider.search_artists(query.search.trim()).await {
        Outcome::Results(artists) => artists,
        Outcome::Empty => Vec::new(),
        Outcome::AccessError(error) => return Err(Failure::Provider(error)),
    };
    let candidates = artists.into_iter().map(|artist| Candidate {
        page_url: provider.artist_page(&artist.id),
        artist,
    });
    Ok(Json(candidates.collect()))
}

pub(super) fn provider(app: &App, id: &str) -> Result<Arc<dyn Discography>, Failure> {
    let mut providers = app.discography.providers().catalogues();
    let provider = providers.find(|provider| provider.id() == id);
    provider.cloned().ok_or(Failure::NotFound)
}

#[derive(Deserialize)]
pub struct Pick {
    /// Empty means that this provider does not have the artist.
    source_id: Option<String>,
}

pub async fn pick_match(
    State(app): State<App>,
    Path((id, source)): Path<(i64, String)>,
    Json(pick): Json<Pick>,
) -> Result<StatusCode, Failure> {
    provider(&app, &source)?;
    forget_matches(&app, id).await?;
    let stored = app.db.write(move |tx| {
        tx.execute(
            "INSERT INTO artist_match (artist_id, source, source_id, basis)
             SELECT id, ?2, ?3, 'user' FROM artist WHERE id = ?1
             ON CONFLICT DO UPDATE SET source_id = excluded.source_id, basis = 'user'",
            params![id, source, pick.source_id],
        )
    });
    let answer = found(stored.await?)?;
    app.discography.start(id, true).await?;
    Ok(answer)
}

pub async fn undo_match(
    State(app): State<App>,
    Path((id, source)): Path<(i64, String)>,
) -> Result<StatusCode, Failure> {
    forget_matches(&app, id).await?;
    let removed = app.db.write(move |tx| {
        tx.execute(
            "DELETE FROM artist_match WHERE artist_id = ?1 AND source = ?2",
            params![id, source],
        )
    });
    let answer = found(removed.await?)?;
    app.discography.start(id, true).await?;
    Ok(answer)
}

/// One wrong match makes the others doubtful, except those the user picked.
pub(super) async fn forget_matches(app: &App, id: i64) -> Result<(), DbError> {
    app.db
        .write(move |tx| {
            tx.execute(
                "DELETE FROM artist_match WHERE artist_id = ?1 AND basis != 'user'",
                [id],
            )?;
            tx.execute(
                "UPDATE artist SET image_url = NULL, genres = NULL, releases_checked_at = NULL,
                     about = NULL, about_source = NULL, about_url = NULL, about_checked_at = NULL
                 WHERE id = ?1",
                [id],
            )?;
            tx.execute("DELETE FROM similar_artist WHERE artist_id = ?1", [id])
        })
        .await?;
    Ok(())
}
