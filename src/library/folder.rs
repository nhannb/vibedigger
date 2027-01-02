//! One album, one folder: where an album's files are kept, and what their tags
//! say there.
//!
//! A new file takes the folder and the album tags of its neighbours, not what
//! the services say by now.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use unicode_normalization::UnicodeNormalization;

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::sheet::Sheet;
use super::tags::{self, release_year};
use crate::db::{Db, DbError};
use crate::preferences::Preferences;

/// Albums or folders handled in one go.
const BATCH: usize = 200;

/// What the files of a folder say about their album.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Values {
    pub album: String,
    pub album_artist: String,
    pub year: Option<String>,
    /// The MusicBrainz release ID, or none.
    pub release: Option<String>,
}

/// An album's folder.
#[derive(Debug, Clone)]
pub struct Found {
    /// None for a folder that is not stored.
    pub id: Option<i64>,
    pub path: String,
    /// Of a stored folder, once read from its files.
    pub values: Option<Values>,
    /// The album whose files say what the folder holds.
    pub album: i64,
}

/// The paths of everything below a folder sort between these two.
pub fn range(folder: &str) -> (String, String) {
    (format!("{folder}/"), format!("{folder}0"))
}

pub fn join(folder: &str, name: &str) -> String {
    match (folder.is_empty(), name.is_empty()) {
        (true, _) => name.to_owned(),
        (_, true) => folder.to_owned(),
        _ => format!("{folder}/{name}"),
    }
}

/// The parts of the template above the album's files, and those below its
/// folder: the file name, or from the disc folder on.
fn split(template: &str) -> (String, String) {
    let parts: Vec<&str> = template.split('/').collect();
    let folders = &parts[..parts.len().saturating_sub(1)];
    let at = { folders.iter() }
        .position(|part| part.contains("{disc}"))
        .unwrap_or(folders.len());
    (parts[..at].join("/"), parts[at..].join("/"))
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}

/// Such as "CD 2" or "Disc 2".
fn is_disc_folder(name: &str) -> bool {
    let name = name.to_lowercase();
    ["cd", "disc", "disk"].iter().any(|word| {
        name.strip_prefix(word)
            .is_some_and(|rest| is_number(rest.trim_start_matches([' ', '.', '_', '-'])))
    })
}

/// The album folder that a file lies in: the folder above a disc folder. None
/// for the music folder itself.
pub fn folder_of<'a>(path: &'a str, template: &str) -> Option<&'a str> {
    let folder = path.rsplit_once('/')?.0;
    let parts: Vec<&str> = template.split('/').collect();
    let folders = &parts[..parts.len().saturating_sub(1)];
    if let Some(at) = folders.iter().position(|part| part.contains("{disc}")) {
        let (before, after) = folders[at].split_once("{disc}")?;
        let names: Vec<&str> = folder.split('/').collect();
        let is_disc = names.get(at).is_some_and(|name| {
            name.strip_prefix(before)
                .and_then(|rest| rest.strip_suffix(after))
                .is_some_and(is_number)
        });
        if is_disc {
            let length = names[..at].iter().map(|name| name.len() + 1).sum::<usize>();
            return folder.get(..length.checked_sub(1)?);
        }
    }
    let (above, name) = folder.rsplit_once('/').unwrap_or(("", folder));
    let folder = if is_disc_folder(name) { above } else { folder };
    (!folder.is_empty()).then_some(folder)
}

/// A name as a disk sees it that takes either case and either way of writing
/// an accent for the same.
pub fn disk_key(path: &str) -> String {
    let composed: String = path.nfc().collect();
    caseless::default_case_fold_str(&composed).nfc().collect()
}

/// Whether the template gives each album a folder of its own.
pub fn has_album_folders(template: &str) -> bool {
    split(template).0.contains("{album}")
}

/// A folder's name with the number that keeps two albums apart.
fn numbered(folder: &str, number: u32) -> String {
    if number > 1 {
        format!("{folder} ({number})")
    } else {
        folder.to_owned()
    }
}

/// Whether the folder is the name with or without such a number.
fn is_numbered(folder: &str, name: &str) -> bool {
    let (folder, name) = (disk_key(folder), disk_key(name));
    folder.strip_prefix(&name).is_some_and(|rest| {
        let number = rest.strip_prefix(" (").and_then(|r| r.strip_suffix(')'));
        rest.is_empty() || number.is_some_and(|n| n.parse::<u32>().is_ok())
    })
}

/// The album that holds folders for itself and its other editions, or for
/// itself alone if it keeps copies.
pub fn family(c: &Connection, album: i64) -> rusqlite::Result<i64> {
    c.prepare_cached(
        "SELECT iif(allow_copies, -id, coalesce(family_id, -id)) FROM album WHERE id = ?1",
    )?
    .query_row([album], |row| row.get(0))
}

/// Who has each album folder that the template could name.
pub struct Holders {
    /// None if the template has no album folders, and so nothing to keep
    /// apart. A folder of several holders has none of them.
    folders: Option<HashMap<String, Option<i64>>>,
}

impl Holders {
    /// Reads every file once. Do it once for all that is asked.
    pub fn load(c: &Connection, template: &str) -> rusqlite::Result<Self> {
        let mut holders = Self {
            folders: has_album_folders(template).then(HashMap::new),
        };
        if holders.folders.is_none() {
            return Ok(holders);
        }
        let mut stored = c.prepare(
            "SELECT path, iif(allow_copies, -album.id, coalesce(family_id, -album.id))
             FROM album_folder JOIN album ON folder_id = album_folder.id",
        )?;
        let mut rows = stored.query([])?;
        while let Some(row) = rows.next()? {
            holders.claim(&row.get::<_, String>(0)?, row.get(1)?);
        }
        let mut files = c.prepare(
            "SELECT path, iif(allow_copies, -album.id, coalesce(family_id, -album.id))
             FROM file JOIN track ON track.id = track_id JOIN album ON album.id = album_id
             WHERE missing_since IS NULL",
        )?;
        let mut rows = files.query([])?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            if let Some(folder) = folder_of(&path, template) {
                holders.claim(folder, row.get(1)?);
            }
        }
        Ok(holders)
    }

    /// Whether no other holds the folder.
    pub fn is_free(&self, folder: &str, family: i64) -> bool {
        let Some(folders) = &self.folders else {
            return true;
        };
        folders
            .get(&disk_key(folder))
            .is_none_or(|holder| *holder == Some(family))
    }

    /// Takes the folder, if no other holds it.
    pub fn claim(&mut self, folder: &str, family: i64) -> bool {
        let Some(folders) = &mut self.folders else {
            return true;
        };
        let holder = folders.entry(disk_key(folder)).or_insert(Some(family));
        if *holder == Some(family) {
            return true;
        }
        *holder = None;
        false
    }

    /// Where the first file of an album goes, without an ending: the place
    /// that the template gives it, with a number on the folder if another album
    /// has that. Also whether it needed one.
    pub fn place(&mut self, template: &str, sheet: &Sheet, album: i64) -> (String, bool) {
        let base = name(template, sheet);
        if self.folders.is_none() || base.is_empty() {
            return (sheet.path(template), false);
        }
        let mut number = 1;
        while !self.is_free(&numbered(&base, number), album) {
            number += 1;
        }
        let folder = numbered(&base, number);
        self.claim(&folder, album);
        (join(&folder, &below(template, sheet)), number > 1)
    }

    /// The name that a folder already has, if it has a number because another
    /// album has the name without.
    pub fn keeps_number<'a>(&self, current: &'a str, name: &str, family: i64) -> Option<&'a str> {
        (!self.is_free(name, family) && is_numbered(current, name) && self.is_free(current, family))
            .then_some(current)
    }
}

/// Whether the folder is where the template puts what is not one album's, such
/// as the artist's folder with "{artist}/{album} - {title}".
fn is_shared_by_design(
    c: &Connection,
    album: i64,
    template: &str,
    folder: &str,
) -> rusqlite::Result<bool> {
    if has_album_folders(template) {
        return Ok(false);
    }
    let above = split(template).0;
    if above.is_empty() {
        return Ok(false);
    }
    let track: Option<i64> = c
        .query_row(
            "SELECT id FROM track WHERE album_id = ?1 LIMIT 1",
            [album],
            |row| row.get(0),
        )
        .optional()?;
    let sheet = match track {
        Some(track) => Sheet::of_track(c, track)?,
        None => None,
    };
    Ok(sheet.is_some_and(|sheet| disk_key(&sheet.path(&above)) == disk_key(folder)))
}

/// The folder that the template gives the album, relative to the music folder.
pub fn name(template: &str, sheet: &Sheet) -> String {
    let (above, _) = split(template);
    if above.is_empty() {
        String::new()
    } else {
        sheet.path(&above)
    }
}

/// The file's path below its album folder, without an ending.
pub fn below(template: &str, sheet: &Sheet) -> String {
    sheet.path(&split(template).1)
}

fn album_of(c: &Connection, track: i64) -> rusqlite::Result<Option<i64>> {
    c.prepare_cached("SELECT album_id FROM track WHERE id = ?1")?
        .query_row([track], |row| row.get(0))
        .optional()
}

/// Whether every song below the folder is on this album or another edition of
/// it.
fn is_own(c: &Connection, album: i64, folder: &str) -> rusqlite::Result<bool> {
    let (from, to) = range(folder);
    c.prepare_cached(
        "SELECT NOT EXISTS (
             SELECT 1 FROM file JOIN track ON track.id = track_id
                 JOIN album ON album.id = album_id
             WHERE path >= ?2 AND path < ?3 AND missing_since IS NULL AND album.id != ?1
                 AND album.family_id IS NOT (SELECT coalesce(family_id, -1) FROM album
                                             WHERE id = ?1))",
    )?
    .query_row(params![album, from, to], |row| row.get(0))
}

/// The paths of the album's files that are in place.
fn paths(c: &Connection, album: i64) -> rusqlite::Result<Vec<String>> {
    c.prepare_cached(
        "SELECT path FROM file JOIN track ON track.id = track_id
         WHERE album_id = ?1 AND missing_since IS NULL ORDER BY path",
    )?
    .query_map([album], |row| row.get(0))?
    .collect()
}

fn values_of(row: &rusqlite::Row<'_>, from: usize) -> rusqlite::Result<Option<Values>> {
    let album: Option<String> = row.get(from)?;
    let artist: Option<String> = row.get(from + 1)?;
    let (year, release) = (row.get(from + 2)?, row.get(from + 3)?);
    Ok(album.zip(artist).map(|(album, album_artist)| Values {
        album,
        album_artist,
        year,
        release,
    }))
}

/// The folder that is stored for the album.
pub fn stored(c: &Connection, album: i64) -> rusqlite::Result<Option<Found>> {
    c.prepare_cached(
        "SELECT f.id, f.path, f.album, f.album_artist, f.year, f.release_mbid
         FROM album JOIN album_folder AS f ON f.id = album.folder_id WHERE album.id = ?1",
    )?
    .query_row([album], |row| {
        Ok(Found {
            id: row.get(0)?,
            path: row.get(1)?,
            values: values_of(row, 2)?,
            album,
        })
    })
    .optional()
}

/// The stored folder, or else the one of its own that has most of its files.
pub fn own(c: &Connection, album: i64, template: &str) -> rusqlite::Result<Option<Found>> {
    if let Some(found) = stored(c, album)? {
        return Ok(Some(found));
    }
    let mut folders: BTreeMap<String, usize> = BTreeMap::new();
    for path in paths(c, album)? {
        if let Some(folder) = folder_of(&path, template) {
            *folders.entry(folder.to_owned()).or_default() += 1;
        }
    }
    let mut folders: Vec<(String, usize)> = folders.into_iter().collect();
    // Of equal ones, the first by name.
    folders.sort_by_key(|(_, files)| std::cmp::Reverse(*files));
    for (path, _) in folders {
        if is_own(c, album, &path)? {
            return Ok(Some(Found {
                id: None,
                path,
                values: None,
                album,
            }));
        }
    }
    Ok(None)
}

/// Where a new file of the album goes: its own folder, or else the one of the
/// edition with the most files. None for the template's place.
pub fn resolve(c: &Connection, album: i64, template: &str) -> rusqlite::Result<Option<Found>> {
    if let Some(found) = own(c, album, template)? {
        return Ok(Some(found));
    }
    let sisters: Vec<i64> = c
        .prepare_cached(
            "SELECT other.id FROM album AS this
             JOIN album AS other ON other.family_id = this.family_id AND other.id != this.id
             JOIN track ON track.album_id = other.id
             JOIN file ON file.track_id = track.id AND missing_since IS NULL
             WHERE this.id = ?1 AND this.allow_copies = 0
             GROUP BY other.id ORDER BY count(*) DESC, other.id",
        )?
        .query_map([album], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    for sister in sisters {
        if let Some(found) = own(c, sister, template)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// A disc folder that the album's other songs of this disc are in.
fn disc_folder(
    c: &Connection,
    album: i64,
    disc: u32,
    folder: &str,
) -> rusqlite::Result<Option<String>> {
    let (from, to) = range(folder);
    let paths: Vec<String> = c
        .prepare_cached(
            "SELECT path FROM file JOIN track ON track.id = track_id
             WHERE album_id = ?1 AND disc = ?2 AND missing_since IS NULL
                 AND path >= ?3 AND path < ?4 ORDER BY path",
        )?
        .query_map(params![album, disc, from, to], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(paths.iter().find_map(|path| {
        let (name, _) = path.get(from.len()..)?.split_once('/')?;
        is_disc_folder(name).then(|| name.to_owned())
    }))
}

/// The files of the folder's albums that are in place.
fn members(c: &Connection, album: i64, folder: &str) -> rusqlite::Result<Vec<String>> {
    let (from, to) = range(folder);
    c.prepare_cached(
        "SELECT path FROM file JOIN track ON track.id = track_id
             JOIN album ON album.id = album_id
         WHERE path >= ?2 AND path < ?3 AND missing_since IS NULL AND read_error IS NULL
             AND (album.id = ?1 OR album.family_id = (SELECT family_id FROM album WHERE id = ?1))
         ORDER BY path",
    )?
    .query_map(params![album, from, to], |row| row.get(0))?
    .collect()
}

/// The album's title and artist, as the database has them.
fn live(c: &Connection, album: i64) -> rusqlite::Result<(String, String)> {
    c.prepare_cached(
        "SELECT title, name FROM album JOIN artist ON artist.id = artist_id WHERE album.id = ?1",
    )?
    .query_row([album], |row| Ok((row.get(0)?, row.get(1)?)))
}

/// What each file says: album, album artist, year and release ID.
type Said = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn read(music: &Path, paths: &[String]) -> Vec<Said> {
    let said = paths.iter().filter_map(|path| {
        let (_, tags) = tags::read(&music.join(path)).ok()?;
        let year = tags.date.as_deref().and_then(release_year);
        Some((
            tags.album,
            tags.album_artist,
            year.map(|year| year.to_string()),
            tags.release_mbid,
        ))
    });
    said.collect()
}

/// What most say. The first of equals.
fn most<T: Clone + Eq + std::hash::Hash>(all: impl Iterator<Item = T> + Clone) -> Option<T> {
    let mut counts: HashMap<T, usize> = HashMap::new();
    for one in all.clone() {
        *counts.entry(one).or_default() += 1;
    }
    let top = counts.values().copied().max()?;
    all.into_iter().find(|one| counts[one] == top)
}

/// The one thing that all say.
fn agreed<T: Clone + Eq>(mut all: impl Iterator<Item = T>) -> Option<T> {
    let first = all.next()?;
    all.all(|one| one == first).then_some(first)
}

/// What most of the folder's files say. None if none can be read.
fn majority(db: &Db, music: &Path, album: i64, folder: &str) -> Result<Option<Values>, DbError> {
    let folder = folder.to_owned();
    let (paths, (title, artist)) =
        db.read_blocking(move |c| Ok((members(c, album, &folder)?, live(c, album)?)))?;
    let said = read(music, &paths);
    if said.is_empty() {
        return Ok(None);
    }
    Ok(Some(Values {
        album: most(said.iter().filter_map(|s| s.0.clone())).unwrap_or(title),
        album_artist: most(said.iter().filter_map(|s| s.1.clone())).unwrap_or(artist),
        year: most(said.iter().map(|s| s.2.clone())).flatten(),
        // Those that have none do not speak against it.
        release: agreed(said.iter().filter_map(|s| s.3.clone())),
    }))
}

/// Saves the values. A release ID that another folder has is left out.
fn save(tx: &Transaction<'_>, id: i64, values: &Values) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE album_folder SET album = ?2, album_artist = ?3, year = ?4,
             release_mbid = (SELECT ?5 WHERE NOT EXISTS
                 (SELECT 1 FROM album_folder WHERE release_mbid = ?5 AND id != ?1))
         WHERE id = ?1",
    )?
    .execute(params![
        id,
        values.album,
        values.album_artist,
        values.year,
        values.release
    ])?;
    Ok(())
}

/// The folder's values, read from its files the first time that they are
/// needed. Call it from a blocking thread, as the others that read files.
pub fn values(db: &Db, music: &Path, found: &Found) -> Result<Option<Values>, DbError> {
    if found.values.is_some() {
        return Ok(found.values.clone());
    }
    let Some(values) = majority(db, music, found.album, &found.path)? else {
        return Ok(None);
    };
    let Some(id) = found.id else {
        return Ok(Some(values));
    };
    let album = found.album;
    db.write_blocking(move |tx| {
        save(tx, id, &values)?;
        Ok(stored(tx, album)?.and_then(|found| found.values))
    })
}

/// Reads the folder's values again, after the user accepted new tags.
pub fn reread(db: &Db, music: &Path, id: i64) -> Result<(), DbError> {
    let found: Option<(i64, String)> = db.read_blocking(move |c| {
        c.query_row(
            "SELECT album.id, album_folder.path FROM album_folder
                 JOIN album ON folder_id = album_folder.id
                 LEFT JOIN track ON album_id = album.id
                 LEFT JOIN file ON track_id = track.id AND missing_since IS NULL
             WHERE album_folder.id = ?1
             GROUP BY album.id ORDER BY count(file.id) DESC, album.id LIMIT 1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
    })?;
    let Some((album, path)) = found else {
        return Ok(());
    };
    if let Some(values) = majority(db, music, album, &path)? {
        db.write_blocking(move |tx| save(tx, id, &values))?;
    }
    Ok(())
}

/// Where a file goes.
pub struct Entry {
    /// What its tags say there.
    pub sheet: Sheet,
    /// Relative to the music folder, without an ending.
    pub stem: String,
    /// Another album has the folder that the template gives, so a number was
    /// added to it.
    pub is_numbered: bool,
}

/// Where a file of the track goes, and what its tags say there.
pub fn enter(
    db: &Db,
    music: &Path,
    track: i64,
    sheet: &Sheet,
    template: &str,
    borrows: bool,
) -> Result<Entry, DbError> {
    let owned = template.to_owned();
    let found = db.read_blocking(move |c| {
        let Some(album) = album_of(c, track)? else {
            return Ok(None);
        };
        let found = if borrows {
            resolve(c, album, &owned)?
        } else {
            own(c, album, &owned)?
        };
        Ok(found.map(|found| (album, found)))
    })?;
    let Some((album, found)) = found else {
        let (owned, new) = (template.to_owned(), sheet.clone());
        let (stem, is_numbered) = db.read_blocking(move |c| {
            let Some(album) = album_of(c, track)? else {
                return Ok((new.path(&owned), false));
            };
            let family = family(c, album)?;
            Ok(Holders::load(c, &owned)?.place(&owned, &new, family))
        })?;
        return Ok(Entry {
            sheet: sheet.clone(),
            stem,
            is_numbered,
        });
    };
    let sheet = match values(db, music, &found)? {
        Some(values) => sheet.in_folder(&values),
        None => sheet.clone(),
    };
    let mut stem = below(template, &sheet);
    if !stem.contains('/') {
        let (folder, disc) = (found.path.clone(), sheet.disc);
        let sub = db.read_blocking(move |c| disc_folder(c, album, disc, &folder))?;
        if let Some(sub) = sub {
            stem = join(&sub, &stem);
        }
    }
    let stem = join(&found.path, &stem);
    Ok(Entry {
        sheet,
        stem,
        is_numbered: false,
    })
}

/// The stored folder that is the album folder of the file. One further up is
/// not its folder.
pub fn containing(c: &Connection, path: &str, template: &str) -> rusqlite::Result<Option<i64>> {
    let Some(folder) = folder_of(path, template) else {
        return Ok(None);
    };
    c.prepare_cached("SELECT id FROM album_folder WHERE path = ?1")?
        .query_row([folder], |row| row.get(0))
        .optional()
}

/// Whether the album belongs in the stored folder.
pub fn belongs(c: &Connection, album: i64, folder: i64) -> rusqlite::Result<bool> {
    c.prepare_cached(
        "SELECT EXISTS (
             SELECT 1 FROM album AS this JOIN album AS owner
                 ON owner.id = this.id OR owner.family_id = this.family_id
             WHERE this.id = ?1 AND owner.folder_id = ?2)",
    )?
    .query_row([album, folder], |row| row.get(0))
}

/// Gives the album the folder, which other editions may have already.
fn assign(tx: &Transaction<'_>, album: i64, path: &str) -> rusqlite::Result<()> {
    // One that no album had any more starts anew.
    tx.prepare_cached(
        "DELETE FROM album_folder WHERE path = ?1
             AND NOT EXISTS (SELECT 1 FROM album WHERE folder_id = album_folder.id)",
    )?
    .execute([path])?;
    tx.prepare_cached("INSERT OR IGNORE INTO album_folder (path) VALUES (?1)")?
        .execute([path])?;
    tx.prepare_cached(
        "UPDATE album SET folder_id = (SELECT id FROM album_folder WHERE path = ?2)
         WHERE id = ?1",
    )?
    .execute(params![album, path])?;
    Ok(())
}

/// Stores the folder of an album that has none, if all its files are in one
/// that holds nothing else.
pub fn settle(tx: &Transaction<'_>, album: i64, template: &str) -> rusqlite::Result<()> {
    if stored(tx, album)?.is_some() {
        return Ok(());
    }
    let paths = paths(tx, album)?;
    let mut folders = paths.iter().map(|path| folder_of(path, template));
    if let Some(folder) = agreed(&mut folders).flatten()
        && is_own(tx, album, folder)?
        && !is_shared_by_design(tx, album, template, folder)?
    {
        assign(tx, album, folder)?;
    }
    Ok(())
}

/// Gives an album back the folder that it had, if its files are there again.
pub fn restore(tx: &Transaction<'_>, album: i64, path: &str) -> rusqlite::Result<()> {
    let (from, to) = range(path);
    let paths = paths(tx, album)?;
    if stored(tx, album)?.is_none() && paths.iter().any(|p| *p >= from && *p < to) {
        assign(tx, album, path)?;
    }
    Ok(())
}

/// The same for the album of a track that a file just arrived for.
pub fn arrived(tx: &Transaction<'_>, track: i64) -> rusqlite::Result<()> {
    let Some(album) = album_of(tx, track)? else {
        return Ok(());
    };
    settle(tx, album, &Preferences::load(tx)?.template)
}

/// Stores the new folder of an album whose files the user moved.
fn follow(tx: &Transaction<'_>, album: i64, template: &str) -> rusqlite::Result<()> {
    let Some(Found {
        id: Some(id), path, ..
    }) = stored(tx, album)?
    else {
        return Ok(());
    };
    let (from, to) = range(&path);
    let paths = paths(tx, album)?;
    // Files in a folder below it have left it too.
    let is_left = |file: &String| folder_of(file, template) != Some(path.as_str());
    if paths.is_empty() || !paths.iter().all(is_left) {
        return Ok(());
    }
    let missing: usize = tx
        .prepare_cached(
            "SELECT count(*) FROM file JOIN track ON track.id = track_id
             WHERE album_id = ?1 AND missing_since IS NOT NULL AND path >= ?2 AND path < ?3",
        )?
        .query_row(params![album, from, to], |row| row.get(0))?;
    // Fewer files elsewhere than are gone from here is no move.
    if paths.len() < missing {
        return Ok(());
    }
    let mut folders = paths.iter().map(|path| folder_of(path, template));
    let Some(folder) = agreed(&mut folders).flatten() else {
        return Ok(());
    };
    if !is_own(tx, album, folder)? {
        return Ok(());
    }
    if is_shared_by_design(tx, album, template, folder)? {
        tx.execute("UPDATE album SET folder_id = NULL WHERE id = ?1", [album])?;
        return Ok(());
    }
    // The values go with the files.
    let moved = tx.execute(
        "UPDATE OR IGNORE album_folder SET path = ?2 WHERE id = ?1
             AND NOT EXISTS (SELECT 1 FROM album WHERE folder_id = ?1 AND id != ?3)",
        params![id, folder, album],
    )?;
    if moved == 0 {
        assign(tx, album, folder)?;
    }
    Ok(())
}

/// Takes over what every file of a folder says, as after a retag elsewhere.
fn agree(db: &Db, music: &Path, id: i64) -> Result<(), DbError> {
    let found: Option<(Values, i64, String)> = db.read_blocking(move |c| {
        c.query_row(
            "SELECT f.album, f.album_artist, f.year, f.release_mbid, album.id, f.path
             FROM album_folder AS f JOIN album ON folder_id = f.id WHERE f.id = ?1 LIMIT 1",
            [id],
            |row| Ok(values_of(row, 0)?.map(|v| (v, row.get(4), row.get(5)))),
        )
        .optional()
        .map(Option::flatten)
        .and_then(|found| {
            found
                .map(|(values, album, path)| Ok((values, album?, path?)))
                .transpose()
        })
    })?;
    let Some((mut values, album, path)) = found else {
        return Ok(());
    };
    let paths = db.read_blocking(move |c| members(c, album, &path))?;
    let said = read(music, &paths);
    if said.is_empty() {
        return Ok(());
    }
    let before = values.clone();
    if let Some(Some(album)) = agreed(said.iter().map(|s| s.0.clone())) {
        values.album = album;
    }
    if let Some(Some(artist)) = agreed(said.iter().map(|s| s.1.clone())) {
        values.album_artist = artist;
    }
    if let Some(year) = agreed(said.iter().map(|s| s.2.clone())) {
        values.year = year;
    }
    if let Some(release) = agreed(said.iter().map(|s| s.3.clone())) {
        values.release = release;
    }
    if values != before {
        db.write_blocking(move |tx| save(tx, id, &values))?;
    }
    Ok(())
}

/// After a scan: stores new and moved folders, and takes over tags that changed.
/// `read_paths` are the files that the scan found new, changed or moved.
pub fn after_scan(db: &Db, music: &Path, read_paths: Vec<String>) -> Result<(), DbError> {
    let template = db.read_blocking(Preferences::load)?.template;
    let albums: Vec<i64> = db.write_blocking(|tx| {
        tx.execute(
            "DELETE FROM album_folder
             WHERE NOT EXISTS (SELECT 1 FROM album WHERE folder_id = album_folder.id)",
            [],
        )?;
        tx.prepare(
            "SELECT DISTINCT album_id FROM file JOIN track ON track.id = track_id
             WHERE missing_since IS NULL ORDER BY album_id",
        )?
        .query_map([], |row| row.get(0))?
        .collect()
    })?;
    for few in albums.chunks(BATCH) {
        let (few, template) = (few.to_vec(), template.clone());
        db.write_blocking(move |tx| {
            few.iter().try_for_each(|&album| {
                follow(tx, album, &template)?;
                settle(tx, album, &template)
            })
        })?;
    }
    let mut folders = HashSet::new();
    for few in read_paths.chunks(BATCH) {
        let (few, template) = (few.to_vec(), template.clone());
        let found = db.read_blocking(move |c| {
            few.iter()
                .map(|path| containing(c, path, &template))
                .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        folders.extend(found.into_iter().flatten());
    }
    folders.into_iter().try_for_each(|id| agree(db, music, id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::naming;

    #[test]
    fn disc_folders_are_part_of_the_folder_above() {
        let usual = naming::DEFAULT;
        assert_eq!(folder_of("a.flac", usual), None);
        assert_eq!(folder_of("CD 1/a.flac", usual), None);
        assert_eq!(folder_of("A/B/a.flac", usual), Some("A/B"));
        assert_eq!(folder_of("A/B/CD2/a.flac", usual), Some("A/B"));
        assert_eq!(folder_of("A/B/Disc 2/a.flac", usual), Some("A/B"));
        assert_eq!(folder_of("A/Discovery/a.flac", usual), Some("A/Discovery"));
        let parts = "{artist}/{album}/Part {disc}/{title}";
        assert_eq!(folder_of("A/B/Part 2/a.flac", parts), Some("A/B"));
        assert_eq!(
            folder_of("A/B/Part two/a.flac", parts),
            Some("A/B/Part two")
        );
        assert_eq!(
            split(parts),
            ("{artist}/{album}".into(), "Part {disc}/{title}".into())
        );
    }
}
