//! Getting songs, and the files that were put aside.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};

use super::library::{PAGE_SIZE, Page, page};
use super::{App, Failure};
use crate::jobs::Refused;
use crate::library::moves::{self, Bin};
use crate::rules::search::Judged;

#[derive(Serialize)]
pub struct Started {
    /// The download, to ask about how it goes.
    id: i64,
}

pub async fn search(
    State(app): State<App>,
    Path(track): Path<i64>,
) -> Result<Json<Started>, Failure> {
    let id = app.downloads.search(track).await?;
    Ok(Json(Started { id }))
}

pub async fn replace(
    State(app): State<App>,
    Path(file): Path<i64>,
) -> Result<Json<Started>, Failure> {
    let id = app.downloads.replace(file).await?;
    Ok(Json(Started { id }))
}

#[derive(Serialize)]
pub struct Deleted {
    /// The entry in the recycle bin, to undo with. None if the file was gone.
    recycled: Option<i64>,
}

pub async fn delete_file(
    State(app): State<App>,
    Path(file): Path<i64>,
) -> Result<Json<Deleted>, Failure> {
    let recycled = app.downloads.delete_file(file).await?;
    Ok(Json(Deleted { recycled }))
}

pub async fn want(State(app): State<App>, Path(track): Path<i64>) -> Result<StatusCode, Failure> {
    app.downloads.want(track).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct Completing {
    songs: usize,
}

pub async fn complete_album(
    State(app): State<App>,
    Path(id): Path<i64>,
) -> Result<Json<Completing>, Failure> {
    // The songs of the edition to complete may not be known yet.
    let target = app.db.read(move |c| crate::library::home::target_of(c, id));
    let read = app.discography.open_album(target.await?).await?;
    read.map_err(Failure::Provider)?;
    let songs = app.downloads.complete_album(id).await?;
    Ok(Json(Completing { songs }))
}

#[derive(Serialize)]
pub struct Download {
    id: i64,
    track_id: Option<i64>,
    album_id: Option<i64>,
    title: String,
    artist: String,
    reason: String,
    state: String,
    size: Option<i64>,
    done_bytes: i64,
    queue_place: Option<i64>,
    /// Who shares the file that is being tried.
    user: Option<String>,
    file: Option<String>,
    is_import: bool,
    /// From a torrent, whose title is the first part of `file`.
    is_torrent: bool,
    verify_state: Option<String>,
    verify_reason: Option<String>,
    error: Option<String>,
    updated_at: i64,
}

const DOWNLOAD: &str = "SELECT download.id, track_id, album_id, download.title, artist, reason,
        state, size, done_bytes, queue_place,
        candidates ->> ('$[' || place || '].user'),
        coalesce(import_path, candidates ->> ('$[' || place || '].path')), error, updated_at,
        import_path IS NOT NULL, uses_torrents,download.verify_state, download.verify_reason
    FROM download LEFT JOIN track ON track.id = track_id";

fn download_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Download> {
    Ok(Download {
        id: row.get(0)?,
        track_id: row.get(1)?,
        album_id: row.get(2)?,
        title: row.get(3)?,
        artist: row.get(4)?,
        reason: row.get(5)?,
        state: row.get(6)?,
        size: row.get(7)?,
        done_bytes: row.get(8)?,
        queue_place: row.get(9)?,
        user: row.get(10)?,
        file: row.get(11)?,
        error: row.get(12)?,
        updated_at: row.get(13)?,
        is_import: row.get(14)?,
        is_torrent: row.get(15)?,
        verify_state: row.get(16)?,
        verify_reason: row.get(17)?,
    })
}

#[derive(Deserialize)]
pub struct PageQuery {
    #[serde(default)]
    page: u32,
}

impl PageQuery {
    pub(super) fn offset(&self) -> i64 {
        i64::from(self.page) * PAGE_SIZE
    }
}

/// The running ones first, and then the latest.
pub async fn list(
    State(app): State<App>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<Download>>, Failure> {
    let rows = app.db.read(move |c| {
        page(
            c,
            "SELECT count(*) FROM download",
            &format!(
                "{DOWNLOAD} ORDER BY CASE state WHEN 'importing' THEN 0 WHEN 'checking' THEN 0
                     WHEN 'transferring' THEN 1 WHEN 'searching' THEN 2 WHEN 'choosing' THEN 2
                     WHEN 'queued' THEN 3 ELSE 4 END, updated_at DESC, download.id DESC"
            ),
            &[],
            query.offset(),
            download_row,
        )
    });
    Ok(Json(rows.await?))
}

#[derive(Serialize)]
pub struct Detail {
    #[serde(flatten)]
    download: Download,
    candidates: Vec<Judged>,
}

pub async fn one(State(app): State<App>, Path(id): Path<i64>) -> Result<Json<Detail>, Failure> {
    let found = app.db.read(move |c| {
        let download = c
            .prepare_cached(&format!("{DOWNLOAD} WHERE download.id = ?1"))?
            .query_row([id], download_row)
            .optional()?;
        let Some(download) = download else {
            return Ok(None);
        };
        let sql = "SELECT coalesce(candidates, '[]') FROM download WHERE id = ?1";
        let candidates: String = c.query_row(sql, [id], |row| row.get(0))?;
        Ok(Some(Detail {
            download,
            candidates: serde_json::from_str(&candidates).unwrap_or_default(),
        }))
    });
    found.await?.map(Json).ok_or(Failure::NotFound)
}

#[derive(Deserialize)]
pub struct Pick {
    /// The place in the list of candidates, from 0.
    place: usize,
}

pub async fn pick(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(pick): Json<Pick>,
) -> Result<StatusCode, Failure> {
    app.downloads.pick(id, pick.place).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct Torrent {
    id: String,
    title: String,
    indexer: String,
    size: u64,
    seeders: Option<u32>,
    quality: Option<String>,
    refusal: Option<String>,
}

#[derive(Serialize)]
pub struct Torrents {
    offers: Vec<Torrent>,
}

pub async fn torrents(
    State(app): State<App>,
    Path(id): Path<i64>,
) -> Result<Json<Torrents>, Failure> {
    let found = app.downloads.torrents_for(id).await?;
    // Not the link, which is between vibedigger and the site.
    let offers = found.into_iter().map(|one| Torrent {
        id: one.offer.id,
        title: one.offer.title,
        indexer: one.offer.indexer,
        size: one.offer.size,
        seeders: one.offer.seeders,
        quality: one.quality,
        refusal: one.refusal,
    });
    Ok(Json(Torrents {
        offers: offers.collect(),
    }))
}

#[derive(Deserialize)]
pub struct PickTorrent {
    offer: String,
}

#[derive(Serialize)]
pub struct PickedTorrent {
    songs: usize,
    busy: usize,
}

pub async fn pick_torrent(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(pick): Json<PickTorrent>,
) -> Result<Json<PickedTorrent>, Failure> {
    // The songs of the edition to complete may not be known yet.
    let target = app.db.read(move |c| crate::library::home::target_of(c, id));
    let read = app.discography.open_album(target.await?).await?;
    read.map_err(Failure::Provider)?;
    let picked = app.downloads.pick_torrent(id, &pick.offer).await?;
    Ok(Json(PickedTorrent {
        songs: picked.songs,
        busy: picked.busy,
    }))
}

pub async fn cancel(State(app): State<App>, Path(id): Path<i64>) -> Result<StatusCode, Failure> {
    app.downloads.cancel(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
pub struct PutAside {
    id: i64,
    title: String,
    artist: String,
    reason: String,
    size: i64,
    /// Who shared it and as what, or where it was in the library.
    source: Option<String>,
    created_at: i64,
}

fn put_aside(row: &rusqlite::Row<'_>) -> rusqlite::Result<PutAside> {
    Ok(PutAside {
        id: row.get(0)?,
        title: row.get(1)?,
        artist: row.get(2)?,
        reason: row.get(3)?,
        size: row.get(4)?,
        source: row.get(5)?,
        created_at: row.get(6)?,
    })
}

pub async fn quarantined(
    State(app): State<App>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<PutAside>>, Failure> {
    let rows = app.db.read(move |c| {
        page(
            c,
            "SELECT count(*) FROM quarantine",
            "SELECT id, title, artist, reason, size, source, created_at FROM quarantine
             ORDER BY created_at DESC, id DESC",
            &[],
            query.offset(),
            put_aside,
        )
    });
    Ok(Json(rows.await?))
}

pub async fn recycled(
    State(app): State<App>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<PutAside>>, Failure> {
    let rows = app.db.read(move |c| {
        page(
            c,
            "SELECT count(*) FROM recycled",
            "SELECT recycled.id, coalesce(title, ''), coalesce(artist_credit, ''), reason, size,
                    original_path, created_at
             FROM recycled LEFT JOIN track ON track.id = track_id
             ORDER BY created_at DESC, recycled.id DESC",
            &[],
            query.offset(),
            put_aside,
        )
    });
    Ok(Json(rows.await?))
}

pub async fn import_anyway(
    State(app): State<App>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Failure> {
    app.downloads.import_anyway(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn delete_quarantined(app: State<App>, id: Path<i64>) -> Result<StatusCode, Failure> {
    delete(app, id, Bin::Quarantine).await
}

pub async fn delete_recycled(app: State<App>, id: Path<i64>) -> Result<StatusCode, Failure> {
    delete(app, id, Bin::Recycled).await
}

async fn delete(
    State(app): State<App>,
    Path(id): Path<i64>,
    bin: Bin,
) -> Result<StatusCode, Failure> {
    let folders = app.downloads.folders().clone();
    let task = move || moves::delete(&app.db, &folders, bin, id);
    finished(tokio::task::spawn_blocking(task).await)
}

pub async fn restore(State(app): State<App>, Path(id): Path<i64>) -> Result<StatusCode, Failure> {
    let folders = app.downloads.folders().clone();
    let task = move || moves::restore(&app.db, &folders, id);
    finished(tokio::task::spawn_blocking(task).await)
}

fn finished(
    task: Result<Result<(), moves::MoveError>, tokio::task::JoinError>,
) -> Result<StatusCode, Failure> {
    let stopped = |_| Failure::Refused("The app failed. Its log says why".into());
    task.map_err(stopped)?.map_err(Refused::from)?;
    Ok(StatusCode::NO_CONTENT)
}
