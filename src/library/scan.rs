//! Comparing the music folder with the index.
//!
//! A scan first only looks. If much of the library seems gone, the drive is
//! probably offline, and the scan stops before it has changed anything.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::params;
use serde::Serialize;
use tokio::runtime::Handle;

use super::catalogue;
use super::index::{self, ReadFile};
use super::tags;
use crate::contracts::LibraryPath;
use crate::db::{Db, DbError};

/// Losing more than one file in this many stops the scan.
const TOO_MANY_LOST: usize = 5;
/// In a small library, a few deleted files are a large share. Fewer than this
/// many never stop a scan.
const FEW_LOST: usize = 10;
/// Files saved together. Between batches other writers get their turn.
const BATCH: usize = 50;

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// Audio files in the folder.
    pub files: usize,
    pub added: usize,
    pub changed: usize,
    pub moved: usize,
    /// Were missing and are back.
    pub returned: usize,
    pub missing: usize,
    /// Of the added and changed files.
    pub unreadable: usize,
    /// Folders that could not be opened, linked folders, and names that are
    /// not valid text.
    pub skipped: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum ScanError {
    #[error("cannot open the music folder {0}: {1}")]
    Folder(PathBuf, io::Error),
    #[error("the music folder is empty, but the library has {0} files. Is the drive connected?")]
    Empty(usize),
    #[error("{lost} of {known} files are gone. Is a drive disconnected? Nothing was changed.")]
    TooManyLost { lost: usize, known: usize },
    #[error(transparent)]
    Database(#[from] DbError),
}

#[derive(Debug, Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
}

struct Found {
    path: LibraryPath,
    size: i64,
    mtime_ns: i64,
}

#[derive(Default)]
struct Walk {
    files: usize,
    skipped: usize,
    /// Ids of indexed files that are in place.
    seen: HashSet<i64>,
    returned: Vec<i64>,
    changed: Vec<Found>,
    new: Vec<Found>,
    /// Places that could not be looked into, so nothing in them is "missing".
    unknown: Vec<String>,
}

struct Unseen {
    id: i64,
    size: i64,
    mtime_ns: i64,
    was_missing: bool,
}

/// Brings the index up to date. Call it from a blocking thread of a runtime.
///
/// `accept_missing` is the user's word that many files are really gone.
pub fn scan(
    db: &Db,
    music_dir: &Path,
    accept_missing: bool,
    progress: &Progress,
) -> Result<Report, ScanError> {
    let runtime = Handle::current();
    let mut walk = walk(db, music_dir, &runtime)?;
    let known: i64 = runtime.block_on(db.read(|c| {
        c.query_row(
            "SELECT count(*) FROM file WHERE missing_since IS NULL",
            [],
            |row| row.get(0),
        )
    }))?;
    let known = usize::try_from(known).unwrap_or(0);
    if walk.files == 0 && known > 0 {
        return Err(ScanError::Empty(known));
    }

    let seen = std::mem::take(&mut walk.seen);
    let unknown = std::mem::take(&mut walk.unknown);
    let unseen = runtime.block_on(db.read(move |c| unseen_files(c, &seen, &unknown)))?;
    let new = std::mem::take(&mut walk.new);
    let (moves, new) = match_moves(new, &unseen);
    let moved_ids: HashSet<i64> = moves.iter().map(|(id, _)| *id).collect();
    let lost: Vec<i64> = unseen
        .iter()
        .filter(|file| !file.was_missing && !moved_ids.contains(&file.id))
        .map(|file| file.id)
        .collect();
    if !accept_missing && lost.len() >= FEW_LOST && lost.len() * TOO_MANY_LOST > known {
        return Err(ScanError::TooManyLost {
            lost: lost.len(),
            known,
        });
    }

    let mut report = Report {
        files: walk.files,
        added: new.len(),
        changed: walk.changed.len(),
        moved: moves.len(),
        returned: walk.returned.len(),
        missing: lost.len(),
        unreadable: 0,
        skipped: walk.skipped,
    };
    let returned = walk.returned;
    let now = unix_now();
    runtime.block_on(db.write(move |tx| {
        for (id, path) in &moves {
            tx.prepare_cached("UPDATE file SET path = ?2, missing_since = NULL WHERE id = ?1")?
                .execute(params![id, path.as_str()])?;
        }
        for id in &returned {
            tx.prepare_cached("UPDATE file SET missing_since = NULL WHERE id = ?1")?
                .execute([id])?;
        }
        for id in &lost {
            tx.prepare_cached("UPDATE file SET missing_since = ?2 WHERE id = ?1")?
                .execute([*id, now])?;
        }
        Ok(())
    }))?;

    let mut to_read = walk.changed;
    to_read.extend(new);
    // Neighbours together, so an album is filed as one.
    to_read.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    progress.total.store(to_read.len(), Ordering::Relaxed);
    let any_read = !to_read.is_empty();
    let mut artists: HashSet<i64> = HashSet::new();
    let mut to_read = to_read.into_iter().peekable();
    while to_read.peek().is_some() {
        let batch: Vec<ReadFile> = to_read
            .by_ref()
            .take(BATCH)
            .map(|found| {
                let content = tags::read(&music_dir.join(found.path.as_str()));
                if let Err(error) = &content {
                    tracing::warn!(path = %found.path, error, "unreadable file");
                    report.unreadable += 1;
                }
                progress.done.fetch_add(1, Ordering::Relaxed);
                ReadFile {
                    path: found.path,
                    size: found.size,
                    mtime_ns: found.mtime_ns,
                    content,
                }
            })
            .collect();
        let touched = runtime.block_on(db.write(move |tx| {
            batch
                .iter()
                .map(|file| index::store_file(tx, file, now))
                .collect::<rusqlite::Result<Vec<_>>>()
        }))?;
        artists.extend(touched.into_iter().flatten());
    }
    if any_read {
        runtime.block_on(db.write(index::remove_empty))?;
    }
    let artists: Vec<i64> = artists.into_iter().collect();
    for few in artists.chunks(BATCH) {
        let few = few.to_vec();
        runtime.block_on(db.write(move |tx| {
            few.iter().try_for_each(|&artist| {
                catalogue::choose_targets(tx, artist)?;
                catalogue::link_songs(tx, artist)
            })
        }))?;
    }
    Ok(report)
}

fn walk(db: &Db, music_dir: &Path, runtime: &Handle) -> Result<Walk, ScanError> {
    let mut walk = Walk::default();
    // Folders still to open, relative to the music folder.
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        let entries = match fs::read_dir(music_dir.join(&folder)) {
            Ok(entries) => entries,
            Err(error) if folder.is_empty() => {
                return Err(ScanError::Folder(music_dir.to_owned(), error));
            }
            Err(error) => {
                tracing::warn!(folder, %error, "cannot open folder");
                walk.skipped += 1;
                walk.unknown.push(format!("{folder}/"));
                continue;
            }
        };
        let mut here = Vec::new();
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    // The rest of this folder is unknown too.
                    tracing::warn!(folder, %error, "cannot read the whole folder");
                    walk.skipped += 1;
                    walk.unknown.push(prefix(&folder));
                    break;
                }
            };
            let Ok(name) = entry.file_name().into_string() else {
                tracing::warn!(path = %entry.path().display(), "the name is not valid text");
                walk.skipped += 1;
                continue;
            };
            // Hidden files, and the thumbnails Synology puts in each folder.
            if name.starts_with('.') || name == "@eaDir" {
                continue;
            }
            let path = format!("{}{name}", prefix(&folder));
            let is_audio = tags::is_audio(&name);
            // Follows links to files. A linked folder could lead back here.
            let details = entry
                .file_type()
                .and_then(|kind| Ok((kind, fs::metadata(entry.path())?)));
            match details {
                Ok((kind, _)) if kind.is_dir() => folders.push(path),
                Ok((_, details)) if details.is_dir() => {
                    tracing::warn!(path, "linked folders are not scanned");
                    walk.skipped += 1;
                }
                Ok((_, details)) if is_audio && details.is_file() => here.push((path, details)),
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(path, %error, "cannot look at this");
                    walk.skipped += 1;
                    walk.unknown.push(path);
                }
            }
        }
        if !here.is_empty() {
            compare_folder(db, here, &mut walk, runtime)?;
        }
    }
    Ok(walk)
}

fn prefix(folder: &str) -> String {
    if folder.is_empty() {
        String::new()
    } else {
        format!("{folder}/")
    }
}

/// Sorts a folder's audio files into unchanged, changed and new.
fn compare_folder(
    db: &Db,
    files: Vec<(String, fs::Metadata)>,
    walk: &mut Walk,
    runtime: &Handle,
) -> Result<(), ScanError> {
    let indexed = runtime.block_on(db.read(move |c| {
        let mut statement = c.prepare_cached(
            "SELECT id, size, mtime_ns, missing_since IS NOT NULL FROM file WHERE path = ?1",
        )?;
        files
            .into_iter()
            .map(|(path, details)| {
                let mut rows = statement.query([&path])?;
                let known = match rows.next()? {
                    Some(row) => Some(Unseen {
                        id: row.get(0)?,
                        size: row.get(1)?,
                        mtime_ns: row.get(2)?,
                        was_missing: row.get(3)?,
                    }),
                    None => None,
                };
                Ok((path, details, known))
            })
            .collect::<rusqlite::Result<Vec<_>>>()
    }))?;
    for (path, details, known) in indexed {
        let Ok(path) = LibraryPath::new(&path) else {
            continue;
        };
        walk.files += 1;
        let size = i64::try_from(details.len()).unwrap_or(i64::MAX);
        let mtime_ns = details.modified().map(unix_nanos).unwrap_or(0);
        match known {
            Some(known) => {
                walk.seen.insert(known.id);
                if known.was_missing {
                    walk.returned.push(known.id);
                }
                if (known.size, known.mtime_ns) != (size, mtime_ns) {
                    walk.changed.push(Found {
                        path,
                        size,
                        mtime_ns,
                    });
                }
            }
            None => walk.new.push(Found {
                path,
                size,
                mtime_ns,
            }),
        }
    }
    Ok(())
}

fn unseen_files(
    connection: &rusqlite::Connection,
    seen: &HashSet<i64>,
    unknown: &[String],
) -> rusqlite::Result<Vec<Unseen>> {
    let mut statement = connection
        .prepare("SELECT id, path, size, mtime_ns, missing_since IS NOT NULL FROM file")?;
    let mut rows = statement.query([])?;
    let mut unseen = Vec::new();
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
        let path = row.get_ref(1)?.as_str()?;
        if seen.contains(&id) || unknown.iter().any(|place| path.starts_with(place.as_str())) {
            continue;
        }
        unseen.push(Unseen {
            id,
            size: row.get(2)?,
            mtime_ns: row.get(3)?,
            was_missing: row.get(4)?,
        });
    }
    Ok(unseen)
}

/// Pairs new files with vanished ones of the same size and modified time.
///
/// Only a pair that is the single possible one counts. Any other file is read
/// again, and then its tags lead it to the same track.
fn match_moves(new: Vec<Found>, unseen: &[Unseen]) -> (Vec<(i64, LibraryPath)>, Vec<Found>) {
    let mut vanished: HashMap<(i64, i64), Vec<i64>> = HashMap::new();
    for file in unseen {
        vanished
            .entry((file.size, file.mtime_ns))
            .or_default()
            .push(file.id);
    }
    let mut arrived: HashMap<(i64, i64), usize> = HashMap::new();
    for file in &new {
        *arrived.entry((file.size, file.mtime_ns)).or_default() += 1;
    }
    let mut moves = Vec::new();
    let mut rest = Vec::new();
    for file in new {
        let key = (file.size, file.mtime_ns);
        match vanished.get(&key).map(Vec::as_slice) {
            Some([id]) if arrived[&key] == 1 => moves.push((*id, file.path)),
            _ => rest.push(file),
        }
    }
    (moves, rest)
}

fn unix_nanos(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_nanos()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_nanos()).unwrap_or(i64::MAX),
    }
}

pub fn unix_now() -> i64 {
    unix_nanos(SystemTime::now()) / 1_000_000_000
}
