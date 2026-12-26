//! Filing one song: which artist, album and track do its tags mean?

use rusqlite::{OptionalExtension, Transaction, params};

use super::tags::{AudioInfo, SongTags, release_year};
use crate::contracts::LibraryPath;
use crate::rules::discography::{ReleaseKind, name_key};
use crate::rules::songs::{song_key, without_guests};

/// A file as found on disk, with what reading it gave.
pub struct ReadFile {
    pub path: LibraryPath,
    pub size: i64,
    pub mtime_ns: i64,
    pub content: Result<(AudioInfo, SongTags), String>,
}

/// Adds or updates a file, and links it to its track. Returns the artist.
pub fn store_file(
    tx: &Transaction<'_>,
    file: &ReadFile,
    now: i64,
) -> rusqlite::Result<Option<i64>> {
    let (artist, track) = match &file.content {
        Ok((_, tags)) => find_or_add_track(tx, tags, &file.path)?.unzip(),
        Err(_) => (None, None),
    };
    store_file_as(tx, file, track, now)?;
    Ok(artist)
}

/// Adds or updates a file of a known track, whatever its tags say.
pub fn store_file_as(
    tx: &Transaction<'_>,
    file: &ReadFile,
    track: Option<i64>,
    now: i64,
) -> rusqlite::Result<()> {
    let (info, error) = match &file.content {
        Ok((info, _)) => (Some(info), None),
        Err(error) => (None, Some(error)),
    };
    tx.prepare_cached(
        "INSERT INTO file (path, size, mtime_ns, track_id, format, bitrate, sample_rate, bit_depth,
                           duration_ms, read_error, added_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT (path) DO UPDATE SET
             size = excluded.size, mtime_ns = excluded.mtime_ns, track_id = excluded.track_id,
             -- A download can be imported while a scan runs, which then finds it too.
             verify_state = CASE WHEN size = excluded.size AND mtime_ns = excluded.mtime_ns
                 THEN verify_state ELSE 'unchecked' END,
             verify_reason = CASE WHEN size = excluded.size AND mtime_ns = excluded.mtime_ns
                 THEN verify_reason END,
             format = excluded.format, bitrate = excluded.bitrate,
             sample_rate = excluded.sample_rate, bit_depth = excluded.bit_depth,
             duration_ms = excluded.duration_ms, read_error = excluded.read_error,
             missing_since = NULL",
    )?
    .execute(params![
        file.path.as_str(),
        file.size,
        file.mtime_ns,
        track,
        info.map(|i| i.format),
        info.and_then(|i| i.bitrate),
        info.and_then(|i| i.sample_rate),
        info.and_then(|i| i.bit_depth),
        info.map(|i| i64::try_from(i.duration_ms).unwrap_or(i64::MAX)),
        error,
        now,
    ])?;
    Ok(())
}

/// Removes tracks, albums and artists that a retag or a delete left without
/// any file. What a provider or the user added stays.
pub fn remove_empty(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    tx.execute_batch(
        "DELETE FROM track WHERE NOT EXISTS (SELECT 1 FROM file WHERE track_id = track.id)
             AND album_id IN (SELECT id FROM album WHERE source IS NULL);
         DELETE FROM album WHERE source IS NULL
             AND NOT EXISTS (SELECT 1 FROM track WHERE album_id = album.id);
         DELETE FROM artist WHERE followed = 0
             AND NOT EXISTS (SELECT 1 FROM album WHERE artist_id = artist.id);",
    )
}

/// The ids of the artist and the track. A song without a title or an artist is
/// left unfiled, not guessed at.
fn find_or_add_track(
    tx: &Transaction<'_>,
    tags: &SongTags,
    path: &LibraryPath,
) -> rusqlite::Result<Option<(i64, i64)>> {
    let Some(title) = &tags.title else {
        return Ok(None);
    };
    // As in import, keep guest credits on the song, not the whole album.
    let lead;
    let artist = if let Some(album_artist) = &tags.album_artist {
        album_artist
    } else if let Some(credit) = &tags.artist {
        lead = without_guests(credit);
        if tags.album.is_some() && !lead.trim().is_empty() {
            &lead
        } else {
            credit
        }
    } else {
        return Ok(None);
    };
    let artist_id = find_or_add_artist(tx, artist, tags.album_artist_mbid.as_deref())?;
    let album_id = find_or_add_album(tx, artist_id, title, tags, path)?;

    let disc = tags.disc.unwrap_or(1);
    // "Song" and "Song (Remastered)" at one place are one track.
    let title_key = song_key(title);
    let mut found = None;
    let mut statement = tx.prepare_cached(
        "SELECT id, title, number, recording_mbid FROM track
         WHERE album_id = ?1 AND disc = ?2 ORDER BY id",
    )?;
    let mut rows = statement.query(params![album_id, disc])?;
    while let Some(row) = rows.next()? {
        let number: Option<u32> = row.get(2)?;
        if tags.number.is_some() && number.is_some() && tags.number != number {
            continue;
        }
        let recording: Option<String> = row.get(3)?;
        let same_recording = recording.is_some() && recording == tags.recording_mbid;
        if same_recording || song_key(row.get_ref(1)?.as_str()?) == title_key {
            found = Some(row.get(0)?);
            break;
        }
    }
    if let Some(id) = found {
        tx.prepare_cached(
            "UPDATE track SET number = coalesce(number, ?2),
                 recording_mbid = coalesce(recording_mbid, ?3), isrc = coalesce(isrc, ?4)
             WHERE id = ?1",
        )?
        .execute(params![id, tags.number, tags.recording_mbid, tags.isrc])?;
        return Ok(Some((artist_id, id)));
    }
    tx.prepare_cached(
        "INSERT INTO track (album_id, artist_credit, title, disc, number, recording_mbid, isrc)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) RETURNING id",
    )?
    .query_row(
        params![
            album_id,
            tags.artist.as_ref().unwrap_or(artist),
            title,
            disc,
            tags.number,
            tags.recording_mbid,
            tags.isrc,
        ],
        |row| Ok(Some((artist_id, row.get(0)?))),
    )
}

pub fn find_or_add_artist(
    tx: &Transaction<'_>,
    name: &str,
    mbid: Option<&str>,
) -> rusqlite::Result<i64> {
    if let Some(mbid) = mbid {
        let known = tx
            .prepare_cached("SELECT id FROM artist WHERE mbid = ?1")?
            .query_row([mbid], |row| row.get(0))
            .optional()?;
        if let Some(id) = known {
            return Ok(id);
        }
    }
    let key = name_key(name);
    // Another id under the same name means another artist.
    let same_name = tx
        .prepare_cached(
            "SELECT id FROM artist WHERE name_key = ?1 AND (?2 IS NULL OR mbid IS NULL)
             ORDER BY id LIMIT 1",
        )?
        .query_row(params![key, mbid], |row| row.get(0))
        .optional()?;
    if let Some(id) = same_name {
        if mbid.is_some() {
            tx.prepare_cached("UPDATE artist SET mbid = ?2 WHERE id = ?1")?
                .execute(params![id, mbid])?;
        }
        return Ok(id);
    }
    tx.prepare_cached("INSERT INTO artist (name, name_key, mbid) VALUES (?1, ?2, ?3) RETURNING id")?
        .query_row(params![name, key, mbid], |row| row.get(0))
}

fn find_or_add_album(
    tx: &Transaction<'_>,
    artist_id: i64,
    song_title: &str,
    tags: &SongTags,
    path: &LibraryPath,
) -> rusqlite::Result<i64> {
    // A song outside any album is a release of its own.
    let (title, usual_kind) = match &tags.album {
        Some(album) => (album.as_str(), ReleaseKind::Album),
        None => (song_title, ReleaseKind::Single),
    };
    let title_key = name_key(title);
    let year = tags.date.as_deref().and_then(release_year);

    let same_title: Vec<(i64, Option<i64>)> = tx
        .prepare_cached(
            "SELECT id, release_date FROM album WHERE artist_id = ?1 AND title_key = ?2
             ORDER BY is_target DESC, id",
        )?
        .query_map(params![artist_id, title_key], |row| {
            let date: Option<String> = row.get(1)?;
            Ok((row.get(0)?, date.as_deref().and_then(release_year)))
        })?
        .collect::<rusqlite::Result<_>>()?;
    // Artists reuse titles years apart (Weezer has several "Weezer"), so the
    // year must agree, unless the song lies among that album's files.
    let mut found = same_title
        .iter()
        .find(|(_, other)| *other == year)
        .or_else(|| {
            same_title.iter().find(|(_, other)| match (year, other) {
                (Some(a), Some(b)) => (a - b).abs() <= 1,
                _ => true,
            })
        })
        .map(|(id, _)| *id);
    if found.is_none()
        && let Some((folder, _)) = path.as_str().rsplit_once('/')
    {
        for (id, _) in &same_title {
            let is_neighbour: bool = tx
                .prepare_cached(
                    "SELECT EXISTS (SELECT 1 FROM track JOIN file ON file.track_id = track.id
                     WHERE track.album_id = ?1 AND substr(file.path, 1, length(?2)) = ?2)",
                )?
                .query_row(params![id, format!("{folder}/")], |row| row.get(0))?;
            if is_neighbour {
                found = Some(*id);
                break;
            }
        }
    }
    if let Some(id) = found {
        tx.prepare_cached(
            "UPDATE album SET release_date = ?2 WHERE id = ?1 AND release_date IS NULL",
        )?
        .execute(params![id, tags.date])?;
        return Ok(id);
    }
    tx.prepare_cached(
        "INSERT INTO album (artist_id, title, title_key, kind, release_date)
         VALUES (?1, ?2, ?3, ?4, ?5) RETURNING id",
    )?
    .query_row(
        params![
            artist_id,
            title,
            title_key,
            tags.kind.unwrap_or(usual_kind).as_str(),
            tags.date
        ],
        |row| row.get(0),
    )
}
