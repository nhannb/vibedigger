//! One home for each song: where it belongs, and whether it is there already.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Serialize;

use crate::rules::songs::{Same, Track, same_recording};

/// An album that has the song.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Elsewhere {
    pub album_id: i64,
    pub album: String,
    /// One of the song's files there.
    pub file_id: i64,
    /// It may be another recording. The user has to decide.
    pub unsure: bool,
}

struct Row {
    id: i64,
    song: Option<i64>,
    title: String,
    artist: String,
    duration_ms: Option<u64>,
}

impl Row {
    fn track(&self) -> Track<'_> {
        Track {
            title: &self.title,
            artist: &self.artist,
            duration_ms: self.duration_ms,
            recording_mbid: None,
            isrc: None,
        }
    }
}

fn milliseconds(value: Option<i64>) -> Option<u64> {
    value.and_then(|ms| u64::try_from(ms).ok())
}

/// For each song of the album without a file: another album of the artist that
/// has it.
pub fn elsewhere(c: &Connection, album: i64) -> rusqlite::Result<HashMap<i64, Elsewhere>> {
    let missing: Vec<Row> = c
        .prepare_cached(
            "SELECT id, song_id, title, artist_credit, duration_ms FROM track
             WHERE album_id = ?1 AND NOT EXISTS (SELECT 1 FROM file WHERE track_id = track.id)",
        )?
        .query_map([album], |row| {
            Ok(Row {
                id: row.get(0)?,
                song: row.get(1)?,
                title: row.get(2)?,
                artist: row.get(3)?,
                duration_ms: milliseconds(row.get(4)?),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    if missing.is_empty() {
        return Ok(HashMap::new());
    }
    let owned: Vec<(Row, Elsewhere)> = c
        .prepare_cached(
            "SELECT track.id, song_id, track.title, artist_credit, file.duration_ms,
                    album.id, album.title, file.id
             FROM album JOIN track ON album_id = album.id JOIN file ON file.track_id = track.id
             WHERE artist_id = (SELECT artist_id FROM album WHERE id = ?1) AND album.id != ?1
                 AND missing_since IS NULL
             ORDER BY album.id, file.id",
        )?
        .query_map([album], |row| {
            let place = Elsewhere {
                album_id: row.get(5)?,
                album: row.get(6)?,
                file_id: row.get(7)?,
                unsure: false,
            };
            let row = Row {
                id: row.get(0)?,
                song: row.get(1)?,
                title: row.get(2)?,
                artist: row.get(3)?,
                duration_ms: milliseconds(row.get(4)?),
            };
            Ok((row, place))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut found = HashMap::new();
    for song in &missing {
        let same =
            { owned.iter() }.find(|(other, _)| song.song.is_some() && other.song == song.song);
        let place = same.map(|(_, place)| place.clone()).or_else(|| {
            let mut others = owned.iter();
            let unclear = others
                .find(|(other, _)| same_recording(&song.track(), &other.track()) == Same::Unclear);
            unclear.map(|(_, place)| Elsewhere {
                unsure: true,
                ..place.clone()
            })
        });
        if let Some(place) = place {
            found.insert(song.id, place);
        }
    }
    Ok(found)
}

/// The track that a song's file belongs to: the one on the edition that is
/// being completed. A song that a single shares with an album goes to the
/// album.
pub fn home_of(c: &Connection, track: i64) -> rusqlite::Result<i64> {
    let wants_copies = c
        .query_row(
            "SELECT allow_copies FROM track JOIN album ON album.id = album_id WHERE track.id = ?1",
            [track],
            |row| row.get(0),
        )
        .optional()?;
    if wants_copies != Some(false) {
        return Ok(track);
    }
    let home = c
        .prepare_cached(
            "SELECT other.id FROM track AS this
             JOIN album AS this_album ON this_album.id = this.album_id
             JOIN track AS other ON other.song_id = this.song_id
             JOIN album ON album.id = other.album_id
             WHERE this.id = ?1 AND album.is_target = 1
                 AND album.artist_id = this_album.artist_id
             ORDER BY album.family_id IS this_album.family_id
                          AND this_album.kind IN ('album', 'ep') DESC,
                      CASE album.kind WHEN 'album' THEN 0 WHEN 'ep' THEN 1
                                      WHEN 'single' THEN 2 ELSE 3 END,
                      -- Studio albums before live ones.
                      album.also IS NOT NULL,
                      album.track_count DESC, album.release_date, other.id
             LIMIT 1",
        )?
        .query_row([track], |row| row.get(0))
        .optional()?;
    Ok(home.unwrap_or(track))
}

/// The edition that is completed in place of this album.
pub fn target_of(c: &Connection, album: i64) -> rusqlite::Result<i64> {
    let target = c
        .query_row(
            "SELECT target.id FROM album JOIN album AS target ON target.family_id = album.family_id
             WHERE album.id = ?1 AND target.is_target = 1 AND album.allow_copies = 0",
            [album],
            |row| row.get(0),
        )
        .optional()?;
    Ok(target.unwrap_or(album))
}

/// The songs to fetch to complete an album: each once, on its own home, and
/// none that is owned, may be owned or was deleted by the user.
pub fn songs_to_complete(c: &Connection, album: i64) -> rusqlite::Result<Vec<i64>> {
    let elsewhere = elsewhere(c, album)?;
    let missing: Vec<i64> = c
        .prepare_cached(
            "SELECT id FROM track
             WHERE album_id = ?1 AND NOT EXISTS
                 (SELECT 1 FROM file WHERE track_id = track.id AND missing_since IS NULL)
             ORDER BY disc, number, id",
        )?
        .query_map([album], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut songs = Vec::new();
    let mut seen = HashSet::new();
    for track in missing {
        if elsewhere.contains_key(&track) {
            continue;
        }
        let home = home_of(c, track)?;
        if !is_deleted(c, track)? && seen.insert(home) {
            songs.push(home);
        }
    }
    Ok(songs)
}

/// Whether the song has a file that is in place, on this track or on another
/// one that is surely the same song.
pub fn is_owned(c: &Connection, track: i64) -> rusqlite::Result<bool> {
    c.prepare_cached(
        "SELECT EXISTS (
             SELECT 1 FROM track AS this JOIN album AS here ON here.id = this.album_id
             JOIN track AS other ON other.id = this.id
                 OR (here.allow_copies = 0 AND other.song_id = this.song_id)
             JOIN file ON file.track_id = other.id AND missing_since IS NULL
             WHERE this.id = ?1)",
    )?
    .query_row([track], |row| row.get(0))
}

/// Whether the user deleted the song, on this track or on another one that is
/// the same song.
pub fn is_deleted(c: &Connection, track: i64) -> rusqlite::Result<bool> {
    c.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM track WHERE id = ?1 AND deleted_at IS NOT NULL)
             OR EXISTS (SELECT 1 FROM track WHERE deleted_at IS NOT NULL
                            AND song_id = (SELECT song_id FROM track WHERE id = ?1))",
    )?
    .query_row([track], |row| row.get(0))
}

/// The song has a file again, so it counts as any other.
pub fn forget_deleted(tx: &Transaction<'_>, track: i64) -> rusqlite::Result<()> {
    let mut update = tx.prepare_cached(
        "UPDATE track SET deleted_at = NULL WHERE deleted_at IS NOT NULL AND id = ?1",
    )?;
    update.execute([track])?;
    let mut update = tx.prepare_cached(
        "UPDATE track SET deleted_at = NULL WHERE deleted_at IS NOT NULL
             AND song_id = (SELECT song_id FROM track WHERE id = ?1)",
    )?;
    update.execute([track])?;
    Ok(())
}

/// Puts songs on the list of what to look for. Ones that are on it stay.
pub fn want(tx: &Transaction<'_>, songs: &[i64], now: i64) -> rusqlite::Result<()> {
    let mut insert = tx.prepare_cached(
        "INSERT INTO wanted (track_id, added_at, next_try_at) VALUES (?1, ?2, ?2)
         ON CONFLICT (track_id) DO UPDATE SET next_try_at = excluded.next_try_at",
    )?;
    for song in songs {
        insert.execute(params![song, now])?;
    }
    Ok(())
}
