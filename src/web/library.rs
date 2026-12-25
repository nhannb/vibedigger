//! The library pages: artists, albums and files that need attention.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};

use super::{App, Failure};
use crate::jobs::ScanStatus;
use crate::rules::discography::normalize_title;

const PAGE_SIZE: i64 = 100;

#[derive(Deserialize)]
pub struct ListQuery {
    /// From 0.
    #[serde(default)]
    page: u32,
    #[serde(default)]
    search: String,
    artist: Option<i64>,
}

impl ListQuery {
    fn offset(&self) -> i64 {
        i64::from(self.page) * PAGE_SIZE
    }

    /// Finds the words anywhere in a name. Both sides are normalized, so
    /// "acdc" does not find "AC/DC", but "ac dc" does.
    fn pattern(&self) -> String {
        format!("%{}%", normalize_title(&self.search).replace('_', "\\_"))
    }
}

/// At most one page of rows, so it is small enough to build in memory.
#[derive(Serialize)]
pub struct Page<T> {
    total: i64,
    page_size: i64,
    items: Vec<T>,
}

fn page<T>(
    c: &Connection,
    count: &str,
    select: &str,
    filter: &[&dyn rusqlite::ToSql],
    offset: i64,
    read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Page<T>> {
    let total = c
        .prepare_cached(count)?
        .query_row(filter, |row| row.get(0))?;
    let select = format!("{select} LIMIT {PAGE_SIZE} OFFSET {offset}");
    let items = c
        .prepare_cached(&select)?
        .query_map(filter, read)?
        .collect::<Result<_, _>>()?;
    Ok(Page {
        total,
        page_size: PAGE_SIZE,
        items,
    })
}

#[derive(Serialize)]
pub struct Overview {
    artists: i64,
    albums: i64,
    tracks: i64,
    files: i64,
    missing: i64,
    unreadable: i64,
    untagged: i64,
    scan: ScanStatus,
}

pub async fn overview(State(app): State<App>) -> Result<Json<Overview>, Failure> {
    let scan = app.scan.status().await?;
    let overview = app.db.read(|c| {
        c.query_row(
            "SELECT (SELECT count(*) FROM artist), (SELECT count(*) FROM album),
                    (SELECT count(*) FROM track),
                    (SELECT count(*) FROM file WHERE missing_since IS NULL),
                    (SELECT count(*) FROM file WHERE missing_since IS NOT NULL),
                    (SELECT count(*) FROM file WHERE read_error IS NOT NULL),
                    (SELECT count(*) FROM file WHERE track_id IS NULL AND read_error IS NULL)",
            [],
            |row| {
                Ok(Overview {
                    artists: row.get(0)?,
                    albums: row.get(1)?,
                    tracks: row.get(2)?,
                    files: row.get(3)?,
                    missing: row.get(4)?,
                    unreadable: row.get(5)?,
                    untagged: row.get(6)?,
                    scan,
                })
            },
        )
    });
    Ok(Json(overview.await?))
}

#[derive(Serialize)]
pub struct ArtistRow {
    id: i64,
    name: String,
    albums: i64,
    tracks: i64,
}

pub async fn artists(
    State(app): State<App>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Page<ArtistRow>>, Failure> {
    let rows = app.db.read(move |c| {
        page(
            c,
            "SELECT count(*) FROM artist WHERE name_key LIKE ?1 ESCAPE '\\'",
            "SELECT id, name, (SELECT count(*) FROM album WHERE artist_id = artist.id),
                    (SELECT count(*) FROM track JOIN album ON album.id = track.album_id
                     WHERE album.artist_id = artist.id)
             FROM artist WHERE name_key LIKE ?1 ESCAPE '\\' ORDER BY name_key, id",
            params![query.pattern()],
            query.offset(),
            |row| {
                Ok(ArtistRow {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    albums: row.get(2)?,
                    tracks: row.get(3)?,
                })
            },
        )
    });
    Ok(Json(rows.await?))
}

#[derive(Serialize)]
pub struct AlbumRow {
    id: i64,
    title: String,
    kind: String,
    release_date: Option<String>,
    artist_id: i64,
    artist: String,
    tracks: i64,
}

const ALBUM: &str = "SELECT album.id, title, kind, release_date, artist_id, artist.name,
        (SELECT count(*) FROM track WHERE album_id = album.id)
    FROM album JOIN artist ON artist.id = artist_id";

fn album_row(row: &Row<'_>) -> rusqlite::Result<AlbumRow> {
    Ok(AlbumRow {
        id: row.get(0)?,
        title: row.get(1)?,
        kind: row.get(2)?,
        release_date: row.get(3)?,
        artist_id: row.get(4)?,
        artist: row.get(5)?,
        tracks: row.get(6)?,
    })
}

pub async fn albums(
    State(app): State<App>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Page<AlbumRow>>, Failure> {
    let rows = app.db.read(move |c| {
        // One artist's albums go newest first, and all albums by title.
        let (filter, order) = match query.artist {
            Some(_) => (
                "artist_id = ?2 AND",
                "release_date DESC, title_key, album.id",
            ),
            None => ("?2 IS NULL AND", "title_key, album.id"),
        };
        let filter = format!("WHERE {filter} title_key LIKE ?1 ESCAPE '\\'");
        page(
            c,
            &format!("SELECT count(*) FROM album {filter}"),
            &format!("{ALBUM} {filter} ORDER BY {order}"),
            params![query.pattern(), query.artist],
            query.offset(),
            album_row,
        )
    });
    Ok(Json(rows.await?))
}

#[derive(Serialize)]
pub struct AlbumDetail {
    #[serde(flatten)]
    album: AlbumRow,
    /// One row for each file, or one without a file.
    songs: Vec<Song>,
}

#[derive(Serialize)]
pub struct Song {
    track_id: i64,
    disc: i64,
    number: Option<i64>,
    title: String,
    artist: String,
    path: Option<String>,
    format: Option<String>,
    bitrate: Option<i64>,
    sample_rate: Option<i64>,
    bit_depth: Option<i64>,
    duration_ms: Option<i64>,
    missing: bool,
}

pub async fn album(
    State(app): State<App>,
    Path(id): Path<i64>,
) -> Result<Json<AlbumDetail>, Failure> {
    let found = app.db.read(move |c| {
        let album = c
            .prepare_cached(&format!("{ALBUM} WHERE album.id = ?1"))?
            .query_row([id], album_row)
            .optional()?;
        let songs = c
            .prepare_cached(
                "SELECT track.id, disc, number, title, artist_credit, path, format, bitrate,
                        sample_rate, bit_depth, file.duration_ms, missing_since IS NOT NULL
                 FROM track LEFT JOIN file ON file.track_id = track.id
                 WHERE album_id = ?1 ORDER BY disc, number, track.id, path",
            )?
            .query_map([id], |row| {
                Ok(Song {
                    track_id: row.get(0)?,
                    disc: row.get(1)?,
                    number: row.get(2)?,
                    title: row.get(3)?,
                    artist: row.get(4)?,
                    path: row.get(5)?,
                    format: row.get(6)?,
                    bitrate: row.get(7)?,
                    sample_rate: row.get(8)?,
                    bit_depth: row.get(9)?,
                    duration_ms: row.get(10)?,
                    missing: row.get(11)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(album.map(|album| AlbumDetail { album, songs }))
    });
    found.await?.map(Json).ok_or(Failure::NotFound)
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Problem {
    Missing,
    Unreadable,
    Untagged,
}

#[derive(Deserialize)]
pub struct ProblemQuery {
    problem: Problem,
    #[serde(default)]
    page: u32,
}

#[derive(Serialize)]
pub struct ProblemFile {
    path: String,
    reason: Option<String>,
}

pub async fn problem_files(
    State(app): State<App>,
    Query(query): Query<ProblemQuery>,
) -> Result<Json<Page<ProblemFile>>, Failure> {
    let filter = match query.problem {
        Problem::Missing => "missing_since IS NOT NULL",
        Problem::Unreadable => "read_error IS NOT NULL",
        Problem::Untagged => "track_id IS NULL AND read_error IS NULL",
    };
    let rows = app.db.read(move |c| {
        page(
            c,
            &format!("SELECT count(*) FROM file WHERE {filter}"),
            &format!("SELECT path, read_error FROM file WHERE {filter} ORDER BY path"),
            &[],
            i64::from(query.page) * PAGE_SIZE,
            |row| {
                Ok(ProblemFile {
                    path: row.get(0)?,
                    reason: row.get(1)?,
                })
            },
        )
    });
    Ok(Json(rows.await?))
}

#[derive(Deserialize)]
pub struct ScanQuery {
    #[serde(default)]
    accept_missing: bool,
}

pub async fn start_scan(State(app): State<App>, Query(query): Query<ScanQuery>) -> StatusCode {
    if app.scan.start(query.accept_missing) {
        StatusCode::ACCEPTED
    } else {
        StatusCode::CONFLICT
    }
}
