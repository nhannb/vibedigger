//! The Import page: files that the user put into the import folder.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::artist::provider;
use super::downloads::PageQuery;
use super::library::{Page, page};
use super::search::{Named, named};
use super::{App, Failure};
use crate::contracts::{FoundAlbum, ReleaseSong};
use crate::jobs::Tick;
use crate::library::incoming::Plan;

#[derive(Serialize)]
pub struct List {
    folder: String,
    /// Why nothing can be imported.
    problem: Option<String>,
    looking: bool,
    #[serde(flatten)]
    albums: Page<Card>,
}

#[derive(Serialize)]
struct Card {
    id: i64,
    folder: String,
    /// What the files say.
    artist: Option<String>,
    title: String,
    files: i64,
    matched_artist: Option<String>,
    matched_title: Option<String>,
    /// Files that have a song.
    matched: i64,
    looked: bool,
    error: Option<String>,
    /// How sure the proposal is, from 0 to 100.
    score: Option<u8>,
}

const CARD: &str = "SELECT id, folder, artist, title,
        (SELECT count(*) FROM import_file WHERE import_album_id = import_album.id),
        match ->> '$.album.artist', match ->> '$.album.release.title',
        (SELECT count(song) FROM import_file WHERE import_album_id = import_album.id),
        looked_at IS NOT NULL, error, score
    FROM import_album";

fn card(row: &rusqlite::Row<'_>) -> rusqlite::Result<Card> {
    Ok(Card {
        id: row.get(0)?,
        folder: row.get(1)?,
        artist: row.get(2)?,
        title: row.get(3)?,
        files: row.get(4)?,
        matched_artist: row.get(5)?,
        matched_title: row.get(6)?,
        matched: row.get(7)?,
        looked: row.get(8)?,
        error: row.get(9)?,
        score: row.get(10)?,
    })
}

pub async fn list(
    State(app): State<App>,
    Query(query): Query<PageQuery>,
) -> Result<Json<List>, Failure> {
    let albums = app.db.read(move |c| {
        page(
            c,
            "SELECT count(*) FROM import_album",
            &format!("{CARD} ORDER BY folder, title, id"),
            &[],
            query.offset(),
            card,
        )
    });
    let folders = app.imports.folders();
    Ok(Json(List {
        folder: folders.import.display().to_string(),
        problem: folders.import_problem(),
        looking: app.imports.is_running(),
        albums: albums.await?,
    }))
}

pub async fn look(State(app): State<App>) -> StatusCode {
    app.imports.start();
    StatusCode::ACCEPTED
}

#[derive(Serialize)]
pub struct Detail {
    #[serde(flatten)]
    card: Card,
    looking: bool,
    /// Where releases are looked up.
    services: Vec<Named>,
    release: Option<FoundAlbum>,
    songs: Vec<ReleaseSong>,
    others: Vec<FoundAlbum>,
    files_in_folder: Vec<File>,
    plan: Option<Plan>,
}

#[derive(Serialize)]
struct File {
    id: i64,
    path: String,
    title: String,
    disc: Option<i64>,
    number: Option<i64>,
    duration_ms: Option<i64>,
    format: Option<String>,
    bitrate: Option<i64>,
    sample_rate: Option<i64>,
    bit_depth: Option<i64>,
    size: i64,
    read_error: Option<String>,
    song: Option<i64>,
    /// How its last import went, if there was one.
    state: Option<String>,
    error: Option<String>,
}

fn files(c: &Connection, album: i64) -> rusqlite::Result<Vec<File>> {
    c.prepare_cached(
        "SELECT f.id, f.path, f.title, disc, number, duration_ms, format, bitrate, sample_rate,
                bit_depth, f.size, read_error, song, download.state, download.error
         FROM import_file AS f LEFT JOIN download ON download.id =
             (SELECT max(id) FROM download WHERE import_path = f.path AND import_size = f.size
                  AND import_mtime_ns = f.mtime_ns)
         WHERE import_album_id = ?1 ORDER BY f.path",
    )?
    .query_map([album], |row| {
        Ok(File {
            id: row.get(0)?,
            path: row.get(1)?,
            title: row.get(2)?,
            disc: row.get(3)?,
            number: row.get(4)?,
            duration_ms: row.get(5)?,
            format: row.get(6)?,
            bitrate: row.get(7)?,
            sample_rate: row.get(8)?,
            bit_depth: row.get(9)?,
            size: row.get(10)?,
            read_error: row.get(11)?,
            song: row.get(12)?,
            state: row.get(13)?,
            error: row.get(14)?,
        })
    })?
    .collect()
}

pub async fn one(State(app): State<App>, Path(id): Path<i64>) -> Result<Json<Detail>, Failure> {
    let made = app.imports.preview(id).await?;
    let found = app.db.read(move |c| {
        let card = c
            .prepare_cached(&format!("{CARD} WHERE id = ?1"))?
            .query_row([id], card)
            .optional()?;
        let sql = "SELECT others FROM import_album WHERE id = ?1";
        let others: Option<String> = c
            .query_row(sql, [id], |row| row.get(0))
            .optional()?
            .flatten();
        Ok(card.map(|card| (card, others)).zip(files(c, id).map(Some)?))
    });
    let Some(((card, others), files)) = found.await? else {
        return Err(Failure::NotFound);
    };
    let (found, plan) = made.unzip();
    let (release, songs) = found.map(|found| (found.album, found.songs)).unzip();
    let others = others.and_then(|text| serde_json::from_str(&text).ok());
    let services = &app.discography.providers().discographies;
    Ok(Json(Detail {
        services: services.iter().map(|one| named(one.as_ref())).collect(),
        card,
        looking: app.imports.is_running(),
        release,
        songs: songs.unwrap_or_default(),
        others: others.unwrap_or_default(),
        files_in_folder: files,
        plan,
    }))
}

#[derive(Deserialize)]
pub struct Choice {
    source: String,
    id: String,
}

pub async fn choose(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(choice): Json<Choice>,
) -> Result<StatusCode, Failure> {
    let provider = provider(&app, &choice.source)?;
    let chosen = app
        .imports
        .choose(id, provider.as_ref(), &choice.id)
        .await?;
    chosen.map_err(Failure::Provider)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Song {
    /// The position in the list of songs. Without one, the file stays out.
    song: Option<usize>,
}

pub async fn set_song(
    State(app): State<App>,
    Path((id, file)): Path<(i64, i64)>,
    Json(choice): Json<Song>,
) -> Result<StatusCode, Failure> {
    app.imports.set_song(id, file, choice.song).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Artist {
    /// One who is here. Without an id, somebody new.
    id: Option<i64>,
}

pub async fn set_artist(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(choice): Json<Artist>,
) -> Result<StatusCode, Failure> {
    app.imports.set_artist(id, choice.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct Start {
    /// The release that the page showed.
    source: String,
    id: String,
    files: Vec<Tick>,
}

#[derive(Serialize)]
pub struct Started {
    files: usize,
}

pub async fn start(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(start): Json<Start>,
) -> Result<Json<Started>, Failure> {
    let release = (start.source, start.id);
    let files = app.imports.import(id, release, start.files).await?;
    Ok(Json(Started { files }))
}
