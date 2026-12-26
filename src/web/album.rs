//! One album: its songs, its editions, and where else its songs are.

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use tower_http::services::ServeFile;

use super::library::{ALBUM, AlbumRow, album_row};
use super::{App, Failure};
use crate::contracts::{LibraryPath, Outcome, ReleaseSong};
use crate::library::catalogue;
use crate::library::home::{self, Elsewhere};
use crate::library::moves::Spot;

#[derive(Serialize)]
pub struct AlbumPage {
    #[serde(flatten)]
    album: AlbumRow,
    cover_url: Option<String>,
    /// The provider's list of songs was not read yet.
    needs_songs: bool,
    /// The oldest first. Only one for most albums.
    editions: Vec<Edition>,
    /// One row for each file, or one without a file.
    songs: Vec<Song>,
}

#[derive(Serialize)]
struct Edition {
    id: i64,
    title: String,
    release_date: Option<String>,
    songs: Option<u32>,
    source: Option<&'static str>,
    has_files: bool,
    /// The one that downloads complete.
    is_target: bool,
    /// The user chose it.
    is_locked: bool,
}

#[derive(Serialize)]
struct Song {
    track_id: i64,
    file_id: Option<i64>,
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
    /// The user deleted it, and nothing fetches it by itself.
    deleted: bool,
    /// For a song without a file: an album that has it.
    elsewhere: Option<Elsewhere>,
}

pub async fn page(State(app): State<App>, Path(id): Path<i64>) -> Result<Json<AlbumPage>, Failure> {
    let providers = app.discography.providers().catalogues().cloned();
    let providers: Vec<_> = providers.collect();
    let name = move |source: &str| {
        let provider = providers.iter().find(|provider| provider.id() == source);
        provider.map(|provider| provider.name())
    };
    let found = app.db.read(move |c| {
        let album = c
            .prepare_cached(&format!("{ALBUM} WHERE album.id = ?1"))?
            .query_row([id], album_row)
            .optional()?;
        let Some(album) = album else {
            return Ok(None);
        };
        let mut rows = catalogue::albums(c, album.artist_id)?;
        let Some(this) = rows.iter().find(|row| row.id == id) else {
            return Ok(None);
        };
        let family = this.family;
        let cover_url = this.release.cover_url.clone().or_else(|| {
            let family = family?;
            rows.iter()
                .filter(|row| row.family == Some(family))
                .find_map(|row| row.release.cover_url.clone())
        });
        let needs_songs = !this.songs_checked && !this.release.source.is_empty();
        rows.retain(|row| row.id == id || (family.is_some() && row.family == family));
        rows.sort_by(|a, b| a.release.date.cmp(&b.release.date));
        let editions = rows.into_iter().map(|row| Edition {
            id: row.id,
            title: row.release.title,
            release_date: row.release.date,
            songs: row.release.tracks,
            source: name(&row.release.source),
            has_files: row.has_files,
            is_target: row.is_target,
            is_locked: row.is_locked,
        });
        let editions = editions.collect();
        let mut songs = songs(c, id)?;
        let mut elsewhere = home::elsewhere(c, id)?;
        for song in &mut songs {
            song.elsewhere = elsewhere.remove(&song.track_id);
            song.deleted = song.path.is_none() && home::is_deleted(c, song.track_id)?;
        }
        Ok(Some(AlbumPage {
            album,
            cover_url,
            needs_songs,
            editions,
            songs,
        }))
    });
    found.await?.map(Json).ok_or(Failure::NotFound)
}

fn songs(c: &Connection, album: i64) -> rusqlite::Result<Vec<Song>> {
    c.prepare_cached(
        "SELECT track.id, disc, number, title, artist_credit, path, format, bitrate, sample_rate,
                bit_depth, coalesce(file.duration_ms, track.duration_ms),
                missing_since IS NOT NULL, file.id, deleted_at IS NOT NULL
         FROM track LEFT JOIN file ON file.track_id = track.id
         WHERE album_id = ?1 ORDER BY disc, number, track.id, path",
    )?
    .query_map([album], |row| {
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
            file_id: row.get(12)?,
            deleted: row.get(13)?,
            elsewhere: None,
        })
    })?
    .collect()
}

/// Reads the provider's list of songs, if that was not done yet.
pub async fn read_songs(
    State(app): State<App>,
    Path(id): Path<i64>,
) -> Result<StatusCode, Failure> {
    match app.discography.open_album(id).await? {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(error) => Err(Failure::Provider(error)),
    }
}

/// Leads to a short clip of the song. A browser only plays what the click itself
/// asked for, so the page cannot ask for the address first.
pub async fn clip(State(app): State<App>, Path(id): Path<i64>) -> Result<Response, Failure> {
    let song = app.db.read(move |c| {
        c.query_row(
            "SELECT title, artist_credit, duration_ms, isrc FROM track WHERE id = ?1",
            [id],
            |row| {
                Ok(ReleaseSong {
                    disc: 1,
                    number: 0,
                    title: row.get(0)?,
                    artist: row.get(1)?,
                    duration_ms: row.get(2)?,
                    recording_mbid: None,
                    isrc: row.get(3)?,
                })
            },
        )
        .optional()
    });
    let song = song.await?.ok_or(Failure::NotFound)?;
    match app.discography.providers().clips.clip(&song).await {
        // The address does not work for long.
        Outcome::Results(url) => {
            let not_kept = [(header::CACHE_CONTROL, "no-store")];
            Ok((not_kept, Redirect::temporary(&url)).into_response())
        }
        Outcome::Empty => Err(Failure::NotFound),
        Outcome::AccessError(error) => Err(Failure::Provider(error)),
    }
}

/// The file as it is, or the part of it that the browser asks for.
pub async fn audio(
    State(app): State<App>,
    Path(id): Path<i64>,
    request: Request,
) -> Result<Response, Failure> {
    let path = app.db.read(move |c| {
        let sql = "SELECT path FROM file WHERE id = ?1 AND missing_since IS NULL";
        let path = c.query_row(sql, [id], |row| row.get::<_, String>(0));
        path.optional()
    });
    let path = path.await?.ok_or(Failure::NotFound)?;
    serve_audio(app, id, path, false, request).await
}

pub async fn review_audio(
    State(app): State<App>,
    Path(id): Path<i64>,
    request: Request,
) -> Result<Response, Failure> {
    let path: String = app
        .db
        .read(move |c| {
            c.query_row("SELECT path FROM quarantine WHERE id=?1", [id], |r| {
                r.get(0)
            })
            .optional()
        })
        .await?
        .ok_or(Failure::NotFound)?;
    if !path.starts_with("quarantine/") {
        return Err(Failure::NotFound);
    }
    serve_audio(app, id, path, true, request).await
}

async fn serve_audio(
    app: App,
    id: i64,
    path: String,
    review: bool,
    request: Request,
) -> Result<Response, Failure> {
    let path = LibraryPath::new(path).map_err(|_| Failure::NotFound)?;
    let kind = match path.as_str().rsplit_once('.').map(|(_, ending)| ending) {
        Some(ending) => match ending.to_ascii_lowercase().as_str() {
            "flac" => "audio/flac",
            "mp3" => "audio/mpeg",
            "m4a" => "audio/mp4",
            "aac" => "audio/aac",
            "ogg" | "oga" | "opus" => "audio/ogg",
            "wav" => "audio/wav",
            "aif" | "aiff" => "audio/aiff",
            _ => "application/octet-stream",
        },
        None => "application/octet-stream",
    };
    let file = app.downloads.folders().full(&if review {
        Spot::Work(path)
    } else {
        Spot::Music(path)
    });
    let mut answer = match ServeFile::new(file).try_call(request).await {
        Ok(answer) => answer.map(Body::new),
        Err(error) => {
            tracing::warn!(id, %error, "could not open a file to play it");
            return Err(Failure::NotFound);
        }
    };
    if answer.status().is_success() {
        let headers = answer.headers_mut();
        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
        // The file can be replaced by a better one.
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    Ok(answer)
}

/// A lazy fallback for albums with no catalogue art. Stream a fixed filename
/// from the indexed folder, never a user-supplied path or a symlink outside it.
pub async fn folder_cover(
    State(app): State<App>,
    Path(id): Path<i64>,
    request: Request,
) -> Result<Response, Failure> {
    let path = app
        .db
        .read(move |c| {
            c.query_row(
                "SELECT path FROM track JOIN file ON track.id = file.track_id
            WHERE album_id = ?1 AND missing_since IS NULL ORDER BY track.id LIMIT 1",
                [id],
                |row| row.get::<_, String>(0),
            )
            .optional()
        })
        .await?
        .ok_or(Failure::NotFound)?;
    let path = LibraryPath::new(path).map_err(|_| Failure::NotFound)?;
    let root = tokio::fs::canonicalize(&app.downloads.folders().music)
        .await
        .map_err(|_| Failure::NotFound)?;
    let cover = root.join(path.as_str()).with_file_name("cover.jpg");
    let file = tokio::fs::canonicalize(&cover)
        .await
        .map_err(|_| Failure::NotFound)?;
    if file != cover || !file.starts_with(&root) || file.parent() == Some(root.as_path()) {
        return Err(Failure::NotFound);
    }
    let mut response = ServeFile::new(file)
        .try_call(request)
        .await
        .map_err(|_| Failure::NotFound)?
        .map(Body::new);
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, max-age=3600"),
    );
    Ok(response)
}

/// Makes this the edition to complete, whatever the rules say.
pub async fn lock_edition(app: State<App>, id: Path<i64>) -> Result<StatusCode, Failure> {
    set_lock(app, id, true).await
}

/// Leaves the choice of the edition to the rules again.
pub async fn unlock_edition(app: State<App>, id: Path<i64>) -> Result<StatusCode, Failure> {
    set_lock(app, id, false).await
}

async fn set_lock(
    State(app): State<App>,
    Path(id): Path<i64>,
    locked: bool,
) -> Result<StatusCode, Failure> {
    let changed = app.db.write(move |tx| {
        let sql = "SELECT artist_id FROM album WHERE id = ?1";
        let artist: Option<i64> = tx.query_row(sql, [id], |row| row.get(0)).optional()?;
        let Some(artist) = artist else {
            return Ok(false);
        };
        tx.execute(
            "UPDATE album SET edition_locked = (id = ?1 AND ?2)
             WHERE id = ?1 OR family_id = (SELECT family_id FROM album WHERE id = ?1)",
            rusqlite::params![id, locked],
        )?;
        catalogue::choose_targets(tx, artist)?;
        Ok(true)
    });
    if changed.await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Failure::NotFound)
    }
}
