//! Ordered collections of local tracks. Resolve the current file on every read.
use super::{
    App, Failure,
    downloads::PageQuery,
    library::{Page, page},
};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::StatusCode,
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
pub struct Summary {
    id: i64,
    name: String,
    songs: i64,
    ms: i64,
    covers: Vec<String>,
    server: Option<&'static str>,
    sync: bool,
    pending: bool,
    synced_at: Option<i64>,
    sync_error: Option<String>,
}

pub async fn list(
    State(app): State<App>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<Summary>>, Failure> {
    let server = app
        .discography
        .providers()
        .media_server
        .as_ref()
        .map(|s| s.name());
    const COVERS: &str = "SELECT a.id,a.cover_url FROM playlist_song s
        JOIN track t ON t.id=s.track_id JOIN album a ON a.id=t.album_id
        WHERE playlist_id=?1 GROUP BY a.id ORDER BY min(position) LIMIT 4";
    const LIST: &str = "SELECT p.id,p.name,count(s.track_id),coalesce(sum(t.duration_ms),0),p.sync,p.sync_after=0,p.synced_at,p.sync_error
        FROM playlist p LEFT JOIN playlist_song s ON p.id=s.playlist_id
        LEFT JOIN track t ON t.id=s.track_id GROUP BY p.id ORDER BY p.name COLLATE NOCASE,p.id";
    let found = app
        .db
        .read(move |c| {
            let mut pictures = c.prepare_cached(COVERS)?;
            page(
                c,
                "SELECT count(*) FROM playlist",
                LIST,
                &[],
                query.offset(),
                |r| {
                    let id: i64 = r.get(0)?;
                    let covers = pictures
                        .query_map([id], |row| {
                            let album: i64 = row.get(0)?;
                            Ok(row
                                .get::<_, Option<String>>(1)?
                                .unwrap_or_else(|| format!("/api/albums/{album}/cover")))
                        })?
                        .collect::<Result<_, _>>()?;
                    Ok(Summary {
                        id,
                        name: r.get(1)?,
                        songs: r.get(2)?,
                        ms: r.get(3)?,
                        covers,
                        server,
                        sync: r.get(4)?,
                        pending: r.get(5)?,
                        synced_at: r.get(6)?,
                        sync_error: r.get(7)?,
                    })
                },
            )
        })
        .await?;
    Ok(Json(found))
}

#[derive(Serialize)]
pub struct Song {
    id: i64,
    title: String,
    artist: String,
    album: String,
    ms: Option<i64>,
    file: Option<i64>,
    path: Option<String>,
    album_id: i64,
    artist_id: i64,
}
pub async fn songs(
    State(app): State<App>,
    Path(id): Path<i64>,
    Query(query): Query<PageQuery>,
) -> Result<Json<Page<Song>>, Failure> {
    const SONGS:&str="SELECT t.id,t.title,t.artist_credit,a.title,coalesce(t.duration_ms,f.duration_ms),f.id,f.path,a.id,a.artist_id
        FROM playlist_song s JOIN track t ON t.id=s.track_id JOIN album a ON a.id=t.album_id
        LEFT JOIN file f ON f.id=(SELECT min(id) FROM file WHERE track_id=t.id
            AND missing_since IS NULL AND read_error IS NULL)
        WHERE playlist_id=?1 ORDER BY position";
    let found = app
        .db
        .read(move |c| {
            page(
                c,
                "SELECT count(*) FROM playlist_song WHERE playlist_id=?1",
                SONGS,
                params![id],
                query.offset(),
                |r| {
                    Ok(Song {
                        id: r.get(0)?,
                        title: r.get(1)?,
                        artist: r.get(2)?,
                        album: r.get(3)?,
                        ms: r.get(4)?,
                        file: r.get(5)?,
                        path: r.get(6)?,
                        album_id: r.get(7)?,
                        artist_id: r.get(8)?,
                    })
                },
            )
        })
        .await?;
    Ok(Json(found))
}

#[derive(Deserialize)]
pub struct Create {
    name: String,
    copy: Option<i64>,
}
fn validate(name: &str) -> Result<(), Failure> {
    if name.trim().is_empty() || name.len() > 256 {
        return Err(Failure::Refused("Enter a short playlist name".into()));
    }
    Ok(())
}
pub async fn create(
    State(app): State<App>,
    Json(input): Json<Create>,
) -> Result<Json<i64>, Failure> {
    validate(&input.name)?;
    let id = app
        .db
        .write(move |tx| {
            tx.execute("INSERT INTO playlist(name) VALUES(?1)", [input.name.trim()])?;
            let id = tx.last_insert_rowid();
            if let Some(copy) = input.copy {
                let sql = "INSERT INTO playlist_song SELECT ?1,track_id,position
                FROM playlist_song WHERE playlist_id=?2";
                tx.execute(sql, [id, copy])?;
            }
            Ok(id)
        })
        .await?;
    Ok(Json(id))
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Change {
    Rename(String),
    Sync(bool),
    Track(i64),
    Album(i64),
    Remove(i64),
    Move { track: i64, target: i64 },
}
pub async fn change(
    State(app): State<App>,
    Path(id): Path<i64>,
    Json(change): Json<Change>,
) -> Result<StatusCode, Failure> {
    if let Change::Rename(name) = &change {
        validate(name)?;
    }
    let found = app.db.write(move |tx| apply(tx, id, change)).await?;
    if !found {
        return Err(Failure::Refused(
            "No change. Check that the playlist exists and the tracks are available and new to it"
                .into(),
        ));
    }
    Ok(StatusCode::NO_CONTENT)
}
pub async fn remove(State(app): State<App>, Path(id): Path<i64>) -> Result<StatusCode, Failure> {
    app.db
        .write(move |tx| tx.execute("DELETE FROM playlist WHERE id=?1", [id]))
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn apply(tx: &rusqlite::Transaction<'_>, id: i64, change: Change) -> rusqlite::Result<bool> {
    if !tx
        .prepare_cached("SELECT 1 FROM playlist WHERE id=?1")?
        .exists([id])?
    {
        return Ok(false);
    }
    match change {
        Change::Sync(enabled) => {
            tx.execute(
                "UPDATE playlist SET sync=?2 WHERE id=?1",
                params![id, enabled],
            )?;
        }
        Change::Rename(name) => {
            tx.execute(
                "UPDATE playlist SET name=?2 WHERE id=?1",
                params![id, name.trim()],
            )?;
        }
        Change::Remove(track) => {
            tx.execute(
                "DELETE FROM playlist_song WHERE playlist_id=?1 AND track_id=?2",
                [id, track],
            )?;
        }
        Change::Track(t) | Change::Album(t) => {
            let (track, album) = if matches!(change, Change::Track(_)) {
                (Some(t), None)
            } else {
                (None, Some(t))
            };
            let sql="INSERT OR IGNORE INTO playlist_song
                SELECT ?1,t.id,(SELECT coalesce(max(position),0) FROM playlist_song WHERE playlist_id=?1)+row_number() OVER (ORDER BY t.disc,t.number,t.id)
                FROM track t WHERE (t.id=?2 OR t.album_id=?3) AND EXISTS(SELECT 1 FROM file WHERE track_id=t.id AND missing_since IS NULL AND read_error IS NULL)";
            tx.execute(sql, params![id, track, album])?;
            if tx.changes() == 0 {
                return Ok(false);
            }
        }
        Change::Move { track, target } => {
            let position = |t| {
                tx.query_row(
                    "SELECT position FROM playlist_song WHERE playlist_id=?1 AND track_id=?2",
                    [id, t],
                    |r| r.get::<_, i64>(0),
                )
                .optional()
            };
            let (Some(from), Some(to)) = (position(track)?, position(target)?) else {
                return Ok(false);
            };
            let sql="UPDATE playlist_song SET position=CASE WHEN track_id=?2 THEN ?3 ELSE position+?4 END
                WHERE playlist_id=?1 AND position BETWEEN ?5 AND ?6";
            tx.execute(
                sql,
                [
                    id,
                    track,
                    to,
                    (from - to).signum(),
                    from.min(to),
                    from.max(to),
                ],
            )?;
        }
    }
    Ok(true)
}
