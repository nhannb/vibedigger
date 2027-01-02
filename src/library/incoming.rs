//! The import folder: what lies in it, which album that is, and where it
//! would go.

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use super::folder;
use super::home::{self, Elsewhere};
use super::moves::free_place;
use super::people::{self, SameName, There};
use super::scan::stamp;
use super::sheet::Sheet;
use super::tags::{self, SongTags};
use super::{catalogue, moves};
use crate::contracts::{FoundAlbum, LibraryPath, ReleaseSong};
use crate::db::{Db, DbError};
use crate::preferences::Preferences;
use crate::rules::discography::name_key;
use crate::rules::matching::{Heard, disc_folder, read_folder, read_name, without_disc};
use crate::rules::songs::song_key;

pub const REMOVE_EMPTY: &str = "DELETE FROM import_album WHERE NOT EXISTS
     (SELECT 1 FROM import_file WHERE import_album_id = import_album.id)";
/// Files saved together.
const BATCH: usize = 50;

/// The release that an import album is, with its songs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Match {
    pub album: FoundAlbum,
    pub songs: Vec<ReleaseSong>,
    /// Whether the artist's id is a MusicBrainz id.
    pub is_mbid: bool,
}

impl Match {
    fn artist(&self) -> There {
        There {
            source: self.album.release.source.clone(),
            id: self.album.artist_id.clone(),
            name: self.album.artist.clone(),
            is_mbid: self.is_mbid,
        }
    }
}

/// A file in the import folder, as it was when the user saw it.
#[derive(Debug, Clone)]
pub struct Original {
    /// Relative to the import folder.
    pub path: String,
    pub size: i64,
    pub mtime_ns: i64,
}

impl Original {
    pub fn is_unchanged(&self, folders: &moves::Folders) -> bool {
        let details = fs::symlink_metadata(folders.import.join(&self.path));
        details.is_ok_and(|now| now.is_file() && stamp(&now) == (self.size, self.mtime_ns))
    }

    /// Its name for the time in which it is worked on.
    pub fn held(&self, download: i64) -> String {
        let ending = self.path.rsplit_once('.').map_or("", |(_, ending)| ending);
        moves::holding(&format!("{download}-import.{}", ending.to_lowercase()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    path: String,
    size: i64,
    mtime_ns: i64,
}

/// The audio files in the folder. Hidden and linked ones are left alone.
fn walk(root: &Path) -> std::io::Result<Vec<Found>> {
    let mut files = Vec::new();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        let entries = match fs::read_dir(root.join(&folder)) {
            Ok(entries) => entries,
            Err(error) if folder.is_empty() => return Err(error),
            Err(error) => {
                tracing::warn!(folder, %error, "cannot open a folder to import from");
                continue;
            }
        };
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                tracing::warn!(path = %entry.path().display(), "the name is not valid text");
                continue;
            };
            if name.starts_with('.') || name == "@eaDir" {
                continue;
            }
            let path = if folder.is_empty() {
                name.clone()
            } else {
                format!("{folder}/{name}")
            };
            let Ok(details) = entry.metadata() else {
                continue;
            };
            if details.is_dir() {
                folders.push(path);
            } else if details.is_file() && tags::is_audio(&name) {
                let (size, mtime_ns) = stamp(&details);
                files.push(Found {
                    path,
                    size,
                    mtime_ns,
                });
            }
        }
    }
    files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

#[derive(Debug, thiserror::Error)]
pub enum LookError {
    #[error("cannot open the import folder: {0}")]
    Folder(#[from] std::io::Error),
    #[error(transparent)]
    Database(#[from] DbError),
}

/// Compares the folder with the list, and reads what is new or changed. Call it
/// from a blocking thread. It changes no file.
pub fn look(db: &Db, root: &Path) -> Result<(), LookError> {
    let found = walk(root)?;
    let known: HashMap<String, (i64, i64)> = db.read_blocking(|c| {
        c.prepare("SELECT path, size, mtime_ns FROM import_file")?
            .query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?
            .collect()
    })?;
    let is_known = |file: &Found| known.get(&file.path) == Some(&(file.size, file.mtime_ns));
    let mut gone: BTreeSet<String> = known.keys().cloned().collect();
    for file in &found {
        gone.remove(&file.path);
    }
    let new: Vec<Found> = { found.into_iter() }
        .filter(|file| !is_known(file))
        .collect();
    db.write_blocking(move |tx| gone.iter().try_for_each(|path| forget(tx, path)))?;
    for few in new.chunks(BATCH) {
        let read: Vec<_> = few
            .iter()
            .map(|file| (file.clone(), tags::read(&root.join(&file.path))))
            .collect();
        db.write_blocking(move |tx| {
            for (file, content) in &read {
                forget(tx, &file.path)?;
                store(tx, file, content)?;
            }
            Ok(())
        })?;
    }
    db.write_blocking(|tx| tx.execute(REMOVE_EMPTY, []))?;
    Ok(())
}

/// Takes a file off the list. Its album is looked at again, unless the user has
/// said what it is.
fn forget(tx: &Transaction<'_>, path: &str) -> rusqlite::Result<()> {
    let album: Option<i64> = tx
        .prepare_cached("DELETE FROM import_file WHERE path = ?1 RETURNING import_album_id")?
        .query_row([path], |row| row.get(0))
        .optional()?;
    look_again(tx, album)
}

fn look_again(tx: &Transaction<'_>, album: Option<i64>) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "UPDATE import_album SET looked_at = NULL WHERE id = ?1 AND is_corrected = 0",
    )?
    .execute([album])?;
    Ok(())
}

fn store(
    tx: &Transaction<'_>,
    file: &Found,
    content: &Result<(tags::AudioInfo, SongTags), String>,
) -> rusqlite::Result<()> {
    let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
    let (parent, last) = folder.rsplit_once('/').unwrap_or(("", folder));
    let folder_disc = disc_folder(last);
    // The discs of one album are one album.
    let folder = if folder_disc.is_some() {
        parent
    } else {
        folder
    };
    let (folder_artist, folder_title) = read_folder(folder);

    let none = SongTags::default();
    let (info, tags) = match content {
        Ok((info, tags)) => (Some(info), tags),
        Err(_) => (None, &none),
    };
    let artist = tags
        .album_artist
        .as_deref()
        .or(tags.artist.as_deref())
        .or(folder_artist.as_deref())
        .map(people::lead)
        .map(str::to_owned);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let named = read_name(stem, artist.as_deref());
    let title = tags.title.clone().unwrap_or(named.title);
    let album = tags
        .album
        .as_deref()
        .map(|album| without_disc(album).to_owned());
    let album = album.or(folder_title);
    // A lone song in no folder may be a single.
    let album = album.unwrap_or_else(|| title.clone());

    let id: i64 = tx
        .prepare_cached(
            "INSERT INTO import_album (folder, title_key, artist, title) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (folder, title_key) DO UPDATE SET
                 -- Several artists are no artist to search for.
                 artist = iif(artist = excluded.artist COLLATE NOCASE, artist, NULL)
             RETURNING id",
        )?
        .query_row(params![folder, name_key(&album), artist, album], |row| {
            row.get(0)
        })?;
    look_again(tx, Some(id))?;
    tx.prepare_cached(
        "INSERT INTO import_file (import_album_id, path, size, mtime_ns, title, disc, number,
                                  duration_ms, format, bitrate, sample_rate, bit_depth, read_error)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
    )?
    .execute(params![
        id,
        file.path,
        file.size,
        file.mtime_ns,
        title,
        tags.disc.or(folder_disc).or(named.disc),
        tags.number.or(named.number),
        info.map(|info| i64::try_from(info.duration_ms).unwrap_or(i64::MAX)),
        info.map(|info| info.format),
        info.and_then(|info| info.bitrate),
        info.and_then(|info| info.sample_rate),
        info.and_then(|info| info.bit_depth),
        content.as_ref().err(),
    ])?;
    Ok(())
}

/// The readable files of an import album, for finding their songs.
pub fn heard(c: &Connection, album: i64) -> rusqlite::Result<Vec<(i64, Heard)>> {
    c.prepare_cached(
        "SELECT id, title, disc, number, duration_ms FROM import_file
         WHERE import_album_id = ?1 AND read_error IS NULL ORDER BY path",
    )?
    .query_map([album], |row| {
        let length: Option<i64> = row.get(4)?;
        let heard = Heard {
            title: row.get(1)?,
            disc: row.get(2)?,
            number: row.get(3)?,
            duration_ms: length.and_then(|ms| u64::try_from(ms).ok()),
        };
        Ok((row.get(0)?, heard))
    })?
    .collect()
}

pub fn release(c: &Connection, album: i64) -> rusqlite::Result<Option<Match>> {
    let text: Option<String> = c
        .prepare_cached("SELECT match FROM import_album WHERE id = ?1")?
        .query_row([album], |row| row.get(0))
        .optional()?
        .flatten();
    Ok(text.and_then(|text| serde_json::from_str(&text).ok()))
}

/// A file with a song, as it was when it was looked at.
struct Chosen {
    file: i64,
    song: usize,
    path: String,
    size: i64,
    mtime_ns: i64,
}

fn chosen(c: &Connection, album: i64) -> rusqlite::Result<Vec<Chosen>> {
    c.prepare_cached(
        "SELECT id, song, path, size, mtime_ns FROM import_file
         WHERE import_album_id = ?1 AND song IS NOT NULL AND read_error IS NULL ORDER BY song",
    )?
    .query_map([album], |row| {
        Ok(Chosen {
            file: row.get(0)?,
            song: row.get(1)?,
            path: row.get(2)?,
            size: row.get(3)?,
            mtime_ns: row.get(4)?,
        })
    })?
    .collect()
}

/// What an import would do.
#[derive(Debug, Serialize)]
pub struct Plan {
    /// The artist here that it goes to. Empty for a new one.
    pub artist: Option<SameName>,
    /// Others here with that name. Without an `artist`, and unless the user
    /// said that it is somebody new, one has to be chosen.
    pub namesakes: Vec<SameName>,
    pub is_undecided: bool,
    pub files: Vec<Step>,
}

/// What happens to one file.
#[derive(Debug, Serialize)]
pub struct Step {
    pub file: i64,
    pub song: usize,
    #[serde(skip)]
    pub track: i64,
    #[serde(skip)]
    pub from: Original,
    /// Where it goes in the music folder.
    pub path: String,
    /// The file that the library has for this song. It is only replaced when
    /// the user says so.
    pub existing: Option<Existing>,
    /// Another album that has the song.
    pub elsewhere: Option<Elsewhere>,
}

#[derive(Debug, Serialize)]
pub struct Existing {
    pub id: i64,
    pub path: String,
    pub format: Option<String>,
    pub bitrate: Option<i64>,
    pub sample_rate: Option<i64>,
    pub bit_depth: Option<i64>,
    pub size: i64,
}

/// Works out what an import does, by adding the artist, the album and its songs
/// and asking where each file belongs. `keep` decides whether that stays: a
/// preview takes it all back.
pub fn plan<T>(
    tx: &Transaction<'_>,
    folders: &moves::Folders,
    album: i64,
    found: &Match,
    keep: impl FnOnce(&Plan) -> rusqlite::Result<Option<T>>,
) -> rusqlite::Result<(Plan, Option<T>)> {
    tx.execute_batch("SAVEPOINT plan")?;
    let plan = make(tx, folders, album, found)?;
    let kept = keep(&plan)?;
    if kept.is_none() {
        tx.execute_batch("ROLLBACK TO plan")?;
    }
    tx.execute_batch("RELEASE plan")?;
    Ok((plan, kept))
}

fn make(
    tx: &Transaction<'_>,
    folders: &moves::Folders,
    album: i64,
    found: &Match,
) -> rusqlite::Result<Plan> {
    let there = found.artist();
    let (said, is_new): (Option<i64>, bool) = tx.query_row(
        "SELECT artist_id, is_new_artist FROM import_album WHERE id = ?1",
        [album],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let mut namesakes = people::same_name(tx, &there)?;
    let known = people::known(tx, &there)?;
    // The only one of that name, unless this service says it is another one.
    let only = match namesakes.as_slice() {
        [one] if !one.is_matched => Some(one.id),
        _ => None,
    };
    let artist = known.or(said).or(only.filter(|_| !is_new));
    let mut plan = Plan {
        artist: None,
        is_undecided: artist.is_none() && !is_new && !namesakes.is_empty(),
        files: Vec::new(),
        namesakes: Vec::new(),
    };
    if plan.is_undecided {
        plan.namesakes = namesakes;
        return Ok(plan);
    }
    let id = match artist {
        Some(id) => id,
        None => people::add(tx, &there)?,
    };
    if known.is_none() && artist.is_some() {
        people::pick(tx, id, &there)?;
    }
    if let Some(at) = namesakes.iter().position(|one| Some(one.id) == artist) {
        plan.artist = Some(namesakes.swap_remove(at));
    } else if let Some(id) = artist {
        // Known by its id, under another name.
        plan.artist = Some(people::one(tx, id, &there)?);
    }
    plan.namesakes = namesakes;

    let files = chosen(tx, album)?;
    let needed: Vec<usize> = files.iter().map(|file| file.song).collect();
    let tracks = tracks(tx, id, found, &needed)?;
    let template = Preferences::load(tx)?.template;
    let mut others: HashMap<i64, HashMap<i64, Elsewhere>> = HashMap::new();
    let mut holders = None;
    for file in files {
        let Some(&track) = tracks.get(&file.song) else {
            continue;
        };
        let Some(sheet) = Sheet::of_track(tx, track)? else {
            continue;
        };
        let on: i64 = tx.query_row("SELECT album_id FROM track WHERE id = ?1", [track], |row| {
            row.get(0)
        })?;
        if let std::collections::hash_map::Entry::Vacant(place) = others.entry(on) {
            place.insert(home::elsewhere(tx, on)?);
        }
        let existing = existing(tx, track)?;
        let ending = file.path.rsplit_once('.').map_or("", |(_, ending)| ending);
        let ending = ending.to_lowercase();
        let stem = match folder::resolve(tx, on, &template)? {
            // Its folder's year and title, once these were read from its files.
            Some(found) => {
                let sheet = match &found.values {
                    Some(values) => sheet.in_folder(values),
                    None => sheet.clone(),
                };
                folder::join(&found.path, &folder::below(&template, &sheet))
            }
            None => {
                let holders = match &mut holders {
                    Some(holders) => holders,
                    None => holders.insert(folder::Holders::load(tx, &template)?),
                };
                holders.place(&template, &sheet, folder::family(tx, on)?).0
            }
        };
        let path = format!("{stem}.{ending}");
        // The file that is replaced makes room for the new one.
        let is_free = existing.as_ref().is_some_and(|old| old.path == path);
        let free = LibraryPath::new(path.clone())
            .ok()
            .filter(|_| !is_free)
            .and_then(|path| free_place(folders, &path, &ending).ok());
        plan.files.push(Step {
            file: file.file,
            song: file.song,
            track,
            from: Original {
                path: file.path,
                size: file.size,
                mtime_ns: file.mtime_ns,
            },
            path: free.map_or(path, |spot| spot.path().to_string()),
            existing,
            elsewhere: others.get(&on).and_then(|on| on.get(&track)).cloned(),
        });
    }
    Ok(plan)
}

fn existing(c: &Connection, track: i64) -> rusqlite::Result<Option<Existing>> {
    c.prepare_cached(
        "SELECT id, path, format, bitrate, sample_rate, bit_depth, size FROM file
         WHERE track_id = ?1 AND missing_since IS NULL ORDER BY id LIMIT 1",
    )?
    .query_row([track], |row| {
        Ok(Existing {
            id: row.get(0)?,
            path: row.get(1)?,
            format: row.get(2)?,
            bitrate: row.get(3)?,
            sample_rate: row.get(4)?,
            bit_depth: row.get(5)?,
            size: row.get(6)?,
        })
    })
    .optional()
}

/// Adds the album and its songs if they are not here, and finds the track of
/// each song.
fn tracks(
    tx: &Transaction<'_>,
    artist: i64,
    found: &Match,
    needed: &[usize],
) -> rusqlite::Result<HashMap<usize, i64>> {
    let release = &found.album.release;
    // It may be here from another provider, which can list other songs. Then
    // both editions stand next to each other.
    let mut album = catalogue::add_release(tx, artist, release)?;
    let is_other: bool = tx.query_row(
        "SELECT (source != ?2 OR source_id != ?3) AND songs_checked_at IS NOT NULL
         FROM album WHERE id = ?1",
        params![album, release.source, release.id],
        |row| row.get(0),
    )?;
    if is_other {
        let tracks = listed(tx, album, &found.songs)?;
        if needed.iter().all(|song| tracks.contains_key(song)) {
            return Ok(tracks);
        }
        album = catalogue::add_exactly(tx, artist, release)?;
    }
    catalogue::store_songs(tx, album, &found.songs)?;
    catalogue::link_songs(tx, artist)?;
    catalogue::choose_targets(tx, artist)?;
    listed(tx, album, &found.songs)
}

/// The tracks of the album that are these songs.
fn listed(
    c: &Connection,
    album: i64,
    songs: &[ReleaseSong],
) -> rusqlite::Result<HashMap<usize, i64>> {
    let mut rows: Vec<(i64, u32, Option<u32>, String)> = c
        .prepare_cached(
            "SELECT id, disc, number, title FROM track WHERE album_id = ?1 ORDER BY id",
        )?
        .query_map([album], |row| {
            let key = song_key(row.get_ref(3)?.as_str()?);
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, key))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let mut tracks = HashMap::new();
    // An album can hold one song twice, so the place counts first.
    for by_place in [true, false] {
        for (i, song) in songs.iter().enumerate() {
            if tracks.contains_key(&i) {
                continue;
            }
            let key = song_key(&song.title);
            let found = rows.iter().position(|(_, disc, number, title)| {
                let same_place = *disc == song.disc && *number == Some(song.number);
                *title == key && (same_place || !by_place)
            });
            if let Some(at) = found {
                tracks.insert(i, rows.swap_remove(at).0);
            }
        }
    }
    Ok(tracks)
}
