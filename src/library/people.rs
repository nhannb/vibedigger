//! Which artist here is the one that a provider means.

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Serialize;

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
    c.prepare_cached(
        "SELECT id, name, (SELECT count(DISTINCT album.id) FROM album
                           JOIN track ON album_id = album.id JOIN file ON file.track_id = track.id
                           WHERE artist_id = artist.id) AS albums, followed,
                EXISTS (SELECT 1 FROM artist_match WHERE artist_id = artist.id
                        AND source = ?2 AND source_id IS NOT NULL)
         FROM artist WHERE name_key = ?1 ORDER BY albums DESC, followed DESC, id",
    )?
    .query_map(params![name_key(&there.name), there.source], |row| {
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
    let there = There {
        name,
        ..there.clone()
    };
    let mut all = same_name(c, &there)?.into_iter();
    { all.find(|one| one.id == id) }.ok_or(rusqlite::Error::QueryReturnedNoRows)
}

/// Adds the artist, even next to another one of that name.
pub fn add(tx: &Transaction<'_>, there: &There) -> rusqlite::Result<i64> {
    let mbid = there.is_mbid.then_some(&there.id);
    let id = tx.query_row(
        "INSERT INTO artist (name, name_key, mbid)
         VALUES (?1, ?2, iif(EXISTS (SELECT 1 FROM artist WHERE mbid = ?3), NULL, ?3))
         RETURNING id",
        params![there.name, name_key(&there.name), mbid],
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
