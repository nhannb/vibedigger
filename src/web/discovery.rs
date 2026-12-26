//! The page with what is new.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use rusqlite::OptionalExtension;
use serde::Serialize;

use super::library::{ALBUM, AlbumRow, album_row};
use super::{App, Failure};
use crate::jobs::{Discovery, DiscoveryJob};

#[derive(Serialize)]
pub struct Page {
    #[serde(flatten)]
    discovery: Discovery,
    running: bool,
    /// Of followed artists, from the last three months on, the newest first.
    releases: Vec<NewRelease>,
    /// Whether anybody is followed.
    follows: bool,
    /// Pictures of suggested artists that are already stored, by MusicBrainz
    /// id or an unambiguous name when an id is unavailable.
    portraits: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct NewRelease {
    #[serde(flatten)]
    album: AlbumRow,
    cover_url: Option<String>,
    /// How many songs it has, if that is known.
    songs: Option<i64>,
}

pub async fn page(State(app): State<App>) -> Result<Json<Page>, Failure> {
    let running = app.discovery.is_running();
    let page = app.db.read(move |c| {
        // A year or a month alone says too little.
        let ids: Vec<i64> = c
            .prepare_cached(
                "SELECT album.id FROM album JOIN artist ON artist.id = artist_id
                 WHERE is_target = 1 AND followed = 1 AND source IS NOT NULL
                     AND length(release_date) >= 10 AND release_date >= date('now', '-90 days')
                 ORDER BY release_date DESC, album.id LIMIT 60",
            )?
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut releases = Vec::with_capacity(ids.len());
        for id in ids {
            let sql = format!("{ALBUM} WHERE album.id = ?1");
            let album = c.prepare_cached(&sql)?.query_row([id], album_row)?;
            let (cover_url, songs) = c
                .prepare_cached("SELECT cover_url, track_count FROM album WHERE id = ?1")?
                .query_row([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
            releases.push(NewRelease {
                album,
                cover_url,
                songs,
            });
        }
        let mut discovery = DiscoveryJob::load(c)?;
        let mut portraits: BTreeMap<_, _> = std::mem::take(&mut discovery.pictures)
            .into_iter()
            .collect();
        let mut portrait = c.prepare_cached(
            "SELECT image_url FROM artist WHERE mbid = ?1 AND image_url IS NOT NULL",
        )?;
        let shelved = discovery.shelves.iter().flat_map(|shelf| &shelf.artists);
        for mbid in discovery
            .artists
            .iter()
            .chain(shelved)
            .filter_map(|one| one.mbid.as_ref())
        {
            if let Some(url) = portrait.query_row([mbid], |row| row.get(0)).optional()? {
                portraits.insert(mbid.clone(), url);
            }
        }
        let sql = "SELECT EXISTS (SELECT 1 FROM artist WHERE followed = 1)";
        Ok(Page {
            discovery,
            portraits,
            running,
            releases,
            follows: c.query_row(sql, [], |row| row.get(0))?,
        })
    });
    Ok(Json(page.await?))
}

pub async fn refresh(State(app): State<App>) -> StatusCode {
    app.discovery.start();
    StatusCode::ACCEPTED
}
