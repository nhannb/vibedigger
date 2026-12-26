//! Which artist here is the one that a provider means.

use regex::Regex;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Serialize;
use std::collections::BTreeSet;
use std::sync::LazyLock;

use crate::rules::discography::name_key;

/// An artist at one provider.
#[derive(Debug, Clone)]
pub struct There {
    pub source: String,
    pub id: String,
    pub name: String,
    /// Whether `id` is a MusicBrainz id.
    pub is_mbid: bool,
}

/// An artist here with the same name, who may be somebody else.
#[derive(Debug, Serialize)]
pub struct SameName {
    pub id: i64,
    pub name: String,
    /// Albums with files.
    pub albums: i64,
    pub followed: bool,
    /// Already somebody at the provider that was asked about.
    pub is_matched: bool,
}

/// The artist here who is surely this one.
pub fn known(c: &Connection, there: &There) -> rusqlite::Result<Option<i64>> {
    c.prepare_cached(
        "SELECT id FROM artist
         WHERE id IN (SELECT artist_id FROM artist_match WHERE source = ?1 AND source_id = ?2)
             OR (?3 AND mbid = ?2 AND NOT EXISTS (SELECT 1 FROM artist_match
                 WHERE artist_id = artist.id AND source = ?1))
         ORDER BY EXISTS (SELECT 1 FROM album JOIN track ON album_id = album.id
                          JOIN file ON file.track_id = track.id WHERE artist_id = artist.id) DESC,
                  followed DESC, id
         LIMIT 1",
    )?
    .query_row(params![there.source, there.id, there.is_mbid], |row| {
        row.get(0)
    })
    .optional()
}

/// The artists here with this name, those with music first.
pub fn same_name(c: &Connection, there: &There) -> rusqlite::Result<Vec<SameName>> {
    by_name(c, lead(&there.name), &there.source)
}

fn by_name(c: &Connection, name: &str, source: &str) -> rusqlite::Result<Vec<SameName>> {
    c.prepare_cached(
        "SELECT id, name, (SELECT count(DISTINCT album.id) FROM album
                           JOIN track ON album_id = album.id JOIN file ON file.track_id = track.id
                           WHERE artist_id = artist.id) AS albums, followed,
                EXISTS (SELECT 1 FROM artist_match WHERE artist_id = artist.id
                        AND source = ?2 AND source_id IS NOT NULL)
         FROM artist WHERE name_key = ?1 ORDER BY albums DESC, followed DESC, id",
    )?
    .query_map(params![name_key(name), source], |row| {
        Ok(SameName {
            id: row.get(0)?,
            name: row.get(1)?,
            albums: row.get(2)?,
            followed: row.get(3)?,
            is_matched: row.get(4)?,
        })
    })?
    .collect()
}

/// The same about an artist who is known by an id, whatever the name.
pub fn one(c: &Connection, id: i64, there: &There) -> rusqlite::Result<SameName> {
    let sql = "SELECT name FROM artist WHERE id = ?1";
    let name: String = c.query_row(sql, [id], |row| row.get(0))?;
    let mut all = by_name(c, &name, &there.source)?.into_iter();
    { all.find(|one| one.id == id) }.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Adds the artist, even next to another one of that name.
pub fn add(tx: &Transaction<'_>, there: &There) -> rusqlite::Result<i64> {
    let name = lead(&there.name);
    let mbid = there.is_mbid.then_some(&there.id);
    let id = tx.query_row(
        "INSERT INTO artist (name, name_key, mbid)
         VALUES (?1, ?2, iif(EXISTS (SELECT 1 FROM artist WHERE mbid = ?3), NULL, ?3))
         RETURNING id",
        params![name, name_key(name), mbid],
        |row| row.get(0),
    )?;
    pick(tx, id, there)?;
    Ok(id)
}

/// Remembers that the user said who the artist is at this provider.
pub fn pick(tx: &Transaction<'_>, artist: i64, there: &There) -> rusqlite::Result<usize> {
    tx.execute(
        "INSERT INTO artist_match (artist_id, source, source_id, basis)
         SELECT id, ?2, ?3, 'user' FROM artist WHERE id = ?1
         ON CONFLICT DO UPDATE SET source_id = excluded.source_id, basis = 'user'",
        params![artist, there.source, there.id],
    )
}

/// Require a guest after the marker: Little Feat is a band.
pub(super) fn lead(credit: &str) -> &str {
    static GUEST: LazyLock<Regex> = LazyLock::new(|| {
        crate::rules::text::pattern(r"(?i)(?:\s+[(\[]?|[(\[])(?:feat|ft|featuring)\.?\s+\S")
    });
    GUEST
        .find(credit)
        .map(|m| credit[..m.start()].trim())
        .filter(|name| !name.is_empty())
        .unwrap_or(credit)
}

/// Repair old credits even when the scanner can skip every file. Move albums
/// intact so playlists, downloads and play history keep their track ids.
pub(super) fn merge_guests(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    let mut query = tx.prepare("SELECT id, name, mbid FROM artist WHERE name LIKE '%feat%' OR name LIKE '%ft%' ORDER BY id")?;
    let candidates = query
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Option<String>>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut merged = BTreeSet::new();
    for (old, credit, mbid) in candidates {
        let name = lead(&credit);
        if name == credit {
            continue;
        }
        let key = name_key(name);
        let (count, target): (i64, Option<i64>) = tx.query_row(
            "SELECT count(*), min(id) FROM artist WHERE name_key = ?1 AND id != ?2
             AND (?3 IS NULL OR mbid IS NULL OR mbid = ?3)",
            params![key, old, mbid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let Some(id) = target else {
            tx.execute(
                "UPDATE artist SET name=?1, name_key=?2 WHERE id=?3",
                params![name, key, old],
            )?;
            continue;
        };
        // Never guess between namesakes or discard competing provider records.
        if count != 1
            || tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM artist_match a JOIN artist_match b USING (source)
                 WHERE a.artist_id=?1 AND b.artist_id=?2 AND a.source_id IS NOT b.source_id)",
                [old, id],
                |r| r.get::<_, bool>(0),
            )?
            || !resolve_overlaps(tx, old, id)?
        {
            continue;
        }
        tx.execute(
            "UPDATE album SET artist_id=?2 WHERE artist_id=?1",
            [old, id],
        )?;
        tx.execute(
            "UPDATE import_album SET artist_id=?2 WHERE artist_id=?1",
            [old, id],
        )?;
        tx.execute(
            "INSERT INTO artist_match (artist_id, source, source_id, basis)
             SELECT ?2, source, source_id, basis FROM artist_match WHERE artist_id=?1
             ON CONFLICT DO UPDATE SET basis='user' WHERE excluded.basis='user'",
            [old, id],
        )?;
        tx.execute(
            "UPDATE artist SET followed=1 WHERE id=?2
             AND (SELECT followed FROM artist WHERE id=?1)",
            [old, id],
        )?;
        tx.execute("DELETE FROM artist WHERE id=?1", [old])?;
        tx.execute(
            "UPDATE artist SET mbid=coalesce(mbid,?1) WHERE id=?2",
            params![mbid, id],
        )?;
        merged.insert(id);
    }
    for id in merged {
        super::catalogue::link_songs(tx, id)?;
        super::catalogue::choose_targets(tx, id)?;
    }
    Ok(())
}

/// Both artists may have fetched the same catalogue. Only discard a cached
/// copy if its exact provider release survives and no user state depends on it.
fn resolve_overlaps(tx: &Transaction<'_>, old: i64, target: i64) -> rusqlite::Result<bool> {
    let mut pairs = tx.prepare_cached(
        "SELECT a.id, b.id FROM album a JOIN album b USING (source, source_id)
         WHERE a.artist_id=?1 AND b.artist_id=?2",
    )?;
    let mut protected = tx.prepare_cached(
        "SELECT edition_locked OR is_added OR allow_copies
             OR EXISTS (SELECT 1 FROM torrent WHERE album_id=?1)
             OR EXISTS (SELECT 1 FROM track t WHERE album_id=?1 AND (
                 deleted_at IS NOT NULL OR attempt_count>0 OR attempt_file_id IS NOT NULL
                 OR EXISTS (SELECT 1 FROM file WHERE track_id=t.id)
                 OR EXISTS (SELECT 1 FROM wanted WHERE track_id=t.id)
                 OR EXISTS (SELECT 1 FROM download WHERE track_id=t.id)
                 OR EXISTS (SELECT 1 FROM quarantine WHERE track_id=t.id)
                 OR EXISTS (SELECT 1 FROM recycled WHERE track_id=t.id)
                 OR EXISTS (SELECT 1 FROM playlist_song WHERE track_id=t.id)
                 OR EXISTS (SELECT 1 FROM lyrics WHERE track_id=t.id)))
         FROM album WHERE id=?1",
    )?;
    let mut discard = Vec::new();
    let mut rows = pairs.query([old, target])?;
    while let Some(row) = rows.next()? {
        let (a, b): (i64, i64) = (row.get(0)?, row.get(1)?);
        if !protected.query_row([a], |r| r.get::<_, bool>(0))? {
            discard.push(a);
        } else if !protected.query_row([b], |r| r.get::<_, bool>(0))? {
            discard.push(b);
        } else {
            return Ok(false);
        }
    }
    for id in discard {
        tx.prepare_cached("DELETE FROM album WHERE id=?1")?
            .execute([id])?;
    }
    Ok(true)
}
