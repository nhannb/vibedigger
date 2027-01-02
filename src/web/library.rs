//! The library pages: artists, albums and files that need attention.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};

use super::{App, Failure};
use crate::jobs::{HealthStatus, ScanStatus};
use crate::rules::discography::normalize_title;

pub(super) const PAGE_SIZE: i64 = 100;

#[derive(Deserialize)]
pub struct ListQuery {
    /// From 0.
    #[serde(default)]
    page: u32,
    #[serde(default)]
    search: String,
    #[serde(default)]
    metadata: bool,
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

pub(super) fn page<T>(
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
    version: &'static str,
    artists: i64,
    albums: i64,
    tracks: i64,
    files: i64,
    missing: i64,
    unreadable: i64,
    untagged: i64,
    /// Songs being searched for or fetched.
    downloading: i64,
    quarantined: i64,
    /// Songs that are looked for until they are found.
    wanted: i64,
    /// The albums that got a file last, the newest first.
    latest: Vec<Latest>,
    /// Whether songs can be fetched, and recognised by their sound.
    can_download: bool,
    can_identify: bool,
    has_torrents: bool,
    scan: ScanStatus,
}

#[derive(Serialize)]
pub struct Latest {
    id: i64,
    title: String,
    artist: String,
    cover_url: Option<String>,
    added_at: i64,
}

const LATEST: usize = 6;
/// The page asks for this often, so a large album is not read to its end.
const LATEST_FILES: usize = 500;

fn latest(c: &Connection) -> rusqlite::Result<Vec<Latest>> {
    let mut files = c.prepare_cached(&format!(
        "SELECT album.id, album.title, artist.name, cover_url, file.added_at
         FROM (SELECT track_id, added_at, id FROM file WHERE track_id IS NOT NULL
               ORDER BY added_at DESC, id DESC LIMIT {LATEST_FILES}) AS file
         JOIN track ON track.id = track_id JOIN album ON album.id = album_id
         JOIN artist ON artist.id = artist_id
         ORDER BY file.added_at DESC, file.id DESC"
    ))?;
    let mut files = files.query([])?;
    let mut albums: Vec<Latest> = Vec::with_capacity(LATEST);
    while let Some(row) = files.next()? {
        let id = row.get(0)?;
        if albums.iter().any(|album| album.id == id) {
            continue;
        }
        albums.push(Latest {
            id,
            title: row.get(1)?,
            artist: row.get(2)?,
            cover_url: row.get(3)?,
            added_at: row.get(4)?,
        });
        if albums.len() == LATEST {
            break;
        }
    }
    Ok(albums)
}

pub async fn overview(State(app): State<App>) -> Result<Json<Overview>, Failure> {
    let scan = app.scan.status().await?;
    let (can_download, can_identify) = app.downloads.abilities();
    let has_torrents = app.downloads.has_torrents();
    let overview = app.db.read(move |c| {
        let latest = latest(c)?;
        c.query_row(
            "SELECT (SELECT count(*) FROM artist
                     WHERE id IN (SELECT artist_id FROM album JOIN track ON album_id = album.id
                                  JOIN file ON file.track_id = track.id)),
                    (SELECT count(DISTINCT coalesce(album.family_id, album.id)) FROM track
                     JOIN album ON album.id = track.album_id JOIN file ON file.track_id = track.id),
                    (SELECT count(DISTINCT track_id) FROM file),
                    (SELECT count(*) FROM file WHERE missing_since IS NULL),
                    (SELECT count(*) FROM file WHERE missing_since IS NOT NULL),
                    (SELECT count(*) FROM file WHERE read_error IS NOT NULL),
                    (SELECT count(*) FROM file WHERE track_id IS NULL AND read_error IS NULL),
                    (SELECT count(*) FROM download WHERE state IN
                         ('queued', 'searching', 'transferring', 'checking', 'importing')),
                    (SELECT count(*) FROM quarantine),
                    (SELECT count(*) FROM wanted)",
            [],
            |row| {
                Ok(Overview {
                    version: crate::APP_VERSION,
                    artists: row.get(0)?,
                    albums: row.get(1)?,
                    tracks: row.get(2)?,
                    files: row.get(3)?,
                    missing: row.get(4)?,
                    unreadable: row.get(5)?,
                    untagged: row.get(6)?,
                    downloading: row.get(7)?,
                    quarantined: row.get(8)?,
                    wanted: row.get(9)?,
                    latest,
                    can_download,
                    can_identify,
                    has_torrents,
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
    followed: bool,
    /// As it was read with their releases. Null until then.
    image_url: Option<String>,
}

/// Lists show what has files. What only a provider lists is on its artist's page.
const ALBUM_HAS_FILES: &str = "EXISTS (SELECT 1 FROM track JOIN file ON file.track_id = track.id
    WHERE album_id = album.id)";

pub async fn artists(
    State(app): State<App>,
    Query(query): Query<ListQuery>,
) -> Result<Json<Page<ArtistRow>>, Failure> {
    let rows = app.db.read(move |c| {
        let filter = format!(
            "WHERE name_key LIKE ?1 ESCAPE '\\' AND (followed = 1 OR EXISTS
                 (SELECT 1 FROM album WHERE artist_id = artist.id AND {ALBUM_HAS_FILES}))"
        );
        page(
            c,
            &format!("SELECT count(*) FROM artist {filter}"),
            &format!(
                "SELECT id, name, followed, image_url,
                        (SELECT count(DISTINCT coalesce(album.family_id, album.id)) FROM album
                         JOIN track ON album_id = album.id JOIN file ON file.track_id = track.id
                         WHERE artist_id = artist.id),
                        (SELECT count(DISTINCT track.id) FROM album
                         JOIN track ON album_id = album.id JOIN file ON file.track_id = track.id
                         WHERE artist_id = artist.id)
                 FROM artist {filter} ORDER BY name_key, id"
            ),
            params![query.pattern()],
            query.offset(),
            |row| {
                Ok(ArtistRow {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    followed: row.get(2)?,
                    image_url: row.get(3)?,
                    albums: row.get(4)?,
                    tracks: row.get(5)?,
                })
            },
        )
    });
    Ok(Json(rows.await?))
}

#[derive(Serialize)]
pub struct AlbumRow {
    pub id: i64,
    pub title: String,
    pub kind: String,
    pub release_date: Option<String>,
    pub artist_id: i64,
    pub artist: String,
    /// The songs that have a file.
    pub tracks: i64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct TrackQuery {
    page: u32,
    metadata: bool,
    search: String,
    artist: String,
    album: String,
    year: String,
    /// Only this track. 0 means all.
    id: i64,
}

#[derive(Serialize)]
pub struct TrackHit {
    cover_url: Option<String>,
    id: i64,
    title: String,
    artist: String,
    album: String,
    album_id: i64,
    year: String,
    artist_id: i64,
    /// A file that can be played.
    file_id: Option<i64>,
}

/// The tracks that match a query. `by_id` says that one track is asked for.
fn tracks_from(by_id: bool) -> String {
    // `?6` is bound either way. An `OR` over both cases would scan every track.
    let one = if by_id { "t.id = ?6" } else { "?6 = 0" };
    // Match literal substrings. A second copy of a track must not add a row.
    format!(
        "FROM track t JOIN album a ON a.id = t.album_id
    JOIN artist r ON r.id = a.artist_id
    WHERE (instr(lower(t.title), lower(?1)) > 0 OR (?5 AND (
        instr(lower(t.artist_credit), lower(?1)) > 0
        OR instr(lower(r.name), lower(?1)) > 0
        OR instr(lower(a.title), lower(?1)) > 0)))
      AND (instr(lower(t.artist_credit), lower(?2)) > 0 OR instr(lower(r.name), lower(?2)) > 0)
      AND instr(lower(a.title), lower(?3)) > 0
      AND (?4 = '' OR (substr(a.release_date,1,4) GLOB '[0-9][0-9][0-9][0-9]' AND
      CASE WHEN ?4 GLOB '>[0-9][0-9][0-9][0-9]' THEN substr(a.release_date,1,4)>substr(?4,2)
      WHEN ?4 GLOB '<[0-9][0-9][0-9][0-9]' THEN substr(a.release_date,1,4)<substr(?4,2)
      WHEN ?4 GLOB '[0-9][0-9][0-9][0-9]-[0-9][0-9][0-9][0-9]' THEN substr(a.release_date,1,4) BETWEEN substr(?4,1,4) AND substr(?4,6)
      ELSE substr(a.release_date,1,4)=?4 END))
      AND {one}
      AND EXISTS (SELECT 1 FROM file f WHERE f.track_id = t.id AND f.missing_since IS NULL)"
    )
}

pub async fn tracks(
    State(app): State<App>,
    Query(query): Query<TrackQuery>,
) -> Result<Json<Page<TrackHit>>, Failure> {
    let from = tracks_from(query.id != 0);
    let found = app.db.read(move |c| {
        page(c, &format!("SELECT count(*) {from}"),
            &format!("SELECT t.title, t.artist_credit, a.title, a.id, coalesce(substr(a.release_date, 1, 4), ''),t.id,a.cover_url,a.artist_id,
                (SELECT min(id) FROM file WHERE track_id = t.id AND missing_since IS NULL
                    AND read_error IS NULL)
                {from} ORDER BY t.title COLLATE NOCASE, t.id"),
            params![query.search.trim(),query.artist.trim(),query.album.trim(),query.year.trim(),query.metadata,query.id],
            i64::from(query.page) * PAGE_SIZE,
            |row| Ok(TrackHit {cover_url:row.get(6)?,id:row.get(5)?,title: row.get(0)?, artist: row.get(1)?, album: row.get(2)?,album_id: row.get(3)?,year:row.get(4)?,artist_id:row.get(7)?,file_id:row.get(8)?}))
    }).await?;
    Ok(Json(found))
}

#[derive(Serialize)]
pub struct ListedAlbum {
    #[serde(flatten)]
    album: AlbumRow,
    cover_url: Option<String>,
}

pub const ALBUM: &str = "SELECT album.id, title, kind, release_date, artist_id, artist.name,
        (SELECT count(DISTINCT track.id) FROM track JOIN file ON file.track_id = track.id
         WHERE album_id = album.id)
    FROM album JOIN artist ON artist.id = artist_id";

pub fn album_row(row: &Row<'_>) -> rusqlite::Result<AlbumRow> {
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
) -> Result<Json<Page<ListedAlbum>>, Failure> {
    let rows = app.db.read(move |c| {
        let filter = format!("WHERE (title_key LIKE ?1 ESCAPE '\\' OR (?2 AND EXISTS (SELECT 1 FROM artist WHERE artist.id = album.artist_id
                                          AND artist.name_key LIKE ?1 ESCAPE '\\')))
            AND {ALBUM_HAS_FILES}
            AND (family_id IS NULL OR album.id = (
                SELECT sibling.id FROM album sibling
                WHERE sibling.family_id = album.family_id
                  AND EXISTS (SELECT 1 FROM track t JOIN file f ON f.track_id = t.id WHERE t.album_id = sibling.id)
                ORDER BY (SELECT count(*) FROM track t WHERE t.album_id = sibling.id
                          AND EXISTS (SELECT 1 FROM file f WHERE f.track_id = t.id AND f.missing_since IS NULL)) DESC,
                         sibling.is_target DESC, sibling.id LIMIT 1
            ))");
        let found = page(
            c,
            &format!("SELECT count(*) FROM album {filter}"),
            &format!("{ALBUM} {filter} ORDER BY title_key, album.id"),
            params![query.pattern(), query.metadata],
            query.offset(),
            album_row,
        )?;
        // An edition that only the folder has borrows the cover of another.
        let mut cover = c.prepare_cached(
            "SELECT coalesce(cover_url,
                    (SELECT max(cover_url) FROM album other WHERE other.family_id = album.family_id))
             FROM album WHERE id = ?1",
        )?;
        let items = found.items.into_iter().map(|album| {
            let cover_url = cover.query_row([album.id], |row| row.get(0))?;
            Ok(ListedAlbum { album, cover_url })
        });
        Ok(Page {
            total: found.total,
            page_size: found.page_size,
            items: items.collect::<rusqlite::Result<_>>()?,
        })
    });
    Ok(Json(rows.await?))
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
    id: i64,
    /// None if it is not known which song the file is.
    track_id: Option<i64>,
    /// The song's title, if it is known which song the file is.
    title: Option<String>,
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
            &format!(
                "SELECT file.id, track.title, path, read_error, track.id FROM file
                 LEFT JOIN track ON track.id = track_id WHERE {filter} ORDER BY path"
            ),
            &[],
            i64::from(query.page) * PAGE_SIZE,
            |row| {
                Ok(ProblemFile {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    path: row.get(2)?,
                    reason: row.get(3)?,
                    track_id: row.get(4)?,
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

pub async fn check_status(State(app): State<App>) -> Json<HealthStatus> {
    Json(app.scan.health())
}

pub async fn start_check(State(app): State<App>) -> StatusCode {
    if app.scan.check_files() {
        StatusCode::ACCEPTED
    } else {
        StatusCode::CONFLICT
    }
}

pub async fn start_scan(State(app): State<App>, Query(query): Query<ScanQuery>) -> StatusCode {
    if app.scan.start(query.accept_missing) {
        StatusCode::ACCEPTED
    } else {
        StatusCode::CONFLICT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The player asks for one kept song at a time, which must not read the whole library.
    #[test]
    fn one_track_is_found_by_its_key() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("test.db");
        crate::db::Db::open(&file).unwrap();
        let c = rusqlite::Connection::open(&file).unwrap();
        let sql = format!("EXPLAIN QUERY PLAN SELECT count(*) {}", tracks_from(true));
        let mut statement = c.prepare(&sql).unwrap();
        let steps: Vec<String> = statement
            .query_map(params!["", "", "", "", false, 9], |row| row.get(3))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert!(
            steps
                .iter()
                .any(|step| step.starts_with("SEARCH t USING INTEGER PRIMARY KEY")),
            "{steps:?}"
        );
    }
}
