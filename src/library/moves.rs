//! Moving files so that a crash at any point leaves the old state or the new.
//!
//! Each move is written to `file_op` first. What the move means for the
//! database is saved together with its success, so after a restart
//! [`recover`] knows which moves to finish and which never happened.

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use rusqlite::{OptionalExtension, Transaction, params};

use super::scan::{look_at, unix_now};
use super::{folder, home, index, lyrics};
use crate::contracts::LibraryPath;
use crate::db::{Db, DbError};

/// Inside the downloads folder, which should share a volume with the music.
/// The name is hidden, so slskd and people have less reason to touch it.
const WORK: &str = ".vibedigger";
const HOLDING: &str = "holding";
const QUARANTINE: &str = "quarantine";
const RECYCLED: &str = "recycled";
/// Marks a copy that is not complete. Hidden, so that no scan sees it.
const PART: &str = ".vibedigger-part-";

/// The folders that the app moves files between.
#[derive(Debug, Clone)]
pub struct Folders {
    pub music: PathBuf,
    pub downloads: PathBuf,
    /// Files that the user put there to be imported.
    pub import: PathBuf,
}

impl Folders {
    /// The app's own files: unfinished, quarantined and recycled ones.
    pub fn work(&self) -> PathBuf {
        self.downloads.join(WORK)
    }

    /// Why nothing can be imported from the import folder.
    pub fn import_problem(&self) -> Option<String> {
        let Ok(import) = self.import.canonicalize() else {
            let folder = self.import.display();
            return Some(format!(
                "There is no folder {folder}, or it cannot be opened"
            ));
        };
        for (other, name) in [(&self.music, "music"), (&self.downloads, "downloads")] {
            let Ok(other) = other.canonicalize() else {
                continue;
            };
            if import.starts_with(&other) || other.starts_with(&import) {
                let text = "The import folder and the NAME folder must not be inside each other";
                return Some(text.replace("NAME", name));
            }
        }
        None
    }

    pub fn full(&self, spot: &Spot) -> PathBuf {
        match spot {
            Spot::Music(path) => self.music.join(path.as_str()),
            Spot::Work(path) => self.work().join(path.as_str()),
        }
    }
}

/// A file's place, in a form that outlives a changed mount.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    Music(LibraryPath),
    Work(LibraryPath),
}

impl Spot {
    pub fn music(path: &str) -> Result<Self, MoveError> {
        Ok(Self::Music(LibraryPath::new(path)?))
    }

    pub fn work(path: &str) -> Result<Self, MoveError> {
        Ok(Self::Work(LibraryPath::new(path)?))
    }

    pub fn path(&self) -> &LibraryPath {
        match self {
            Self::Music(path) | Self::Work(path) => path,
        }
    }

    fn text(&self) -> String {
        match self {
            Self::Music(path) => format!("music/{path}"),
            Self::Work(path) => format!("work/{path}"),
        }
    }

    pub fn parse(text: &str) -> Result<Self, MoveError> {
        match text.split_once('/') {
            Some(("music", path)) => Self::music(path),
            Some(("work", path)) => Self::work(path),
            _ => Err(MoveError::Failed(format!("{text} is no known place"))),
        }
    }
}

/// The place for a download that is being worked on.
pub fn holding(name: &str) -> String {
    format!("{HOLDING}/{name}")
}

#[derive(Debug, thiserror::Error)]
pub enum MoveError {
    #[error("there is already a file at {0}")]
    Taken(String),
    #[error("the file is gone: {0}")]
    Gone(String),
    #[error("{0}")]
    Failed(String),
    #[error(transparent)]
    Path(#[from] crate::contracts::PathError),
    #[error(transparent)]
    Database(#[from] DbError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A checked download goes into the library.
    Import,
    /// A download that failed its check is put aside.
    Quarantine,
    /// A library file goes to the recycle bin.
    Recycle,
    /// And back.
    Restore,
    /// Within the library.
    Rename,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Quarantine => "quarantine",
            Self::Recycle => "recycle",
            Self::Restore => "restore",
            Self::Rename => "rename",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "import" => Self::Import,
            "quarantine" => Self::Quarantine,
            "recycle" => Self::Recycle,
            "restore" => Self::Restore,
            _ => Self::Rename,
        }
    }
}

/// One move, and what it is about.
#[derive(Debug, Clone)]
pub struct Move {
    pub kind: Kind,
    pub from: Spot,
    pub to: Spot,
    /// Moves that are undone together.
    pub batch: Option<i64>,
    /// The library file that moves.
    pub file: Option<i64>,
    pub track: Option<i64>,
    pub download: Option<i64>,
    pub reason: Option<String>,
    /// The song's lyrics stay for the file that takes its place.
    pub leaves_lyrics: bool,
}

impl Move {
    pub fn new(kind: Kind, from: Spot, to: Spot) -> Self {
        Self {
            kind,
            from,
            to,
            batch: None,
            file: None,
            track: None,
            download: None,
            reason: None,
            leaves_lyrics: false,
        }
    }
}

/// Moves a file and saves what that means. Call it from a blocking thread.
///
/// Nothing is ever overwritten.
pub fn carry_out(db: &Db, folders: &Folders, step: &Move) -> Result<(), MoveError> {
    let (from, to) = (folders.full(&step.from), folders.full(&step.to));
    if !from.is_file() {
        return Err(MoveError::Gone(step.from.path().to_string()));
    }
    if step.from.text() == step.to.text() {
        return refile(db, step.clone());
    }
    if to.symlink_metadata().is_ok() && !is_same_file(step, &from, &to) {
        return Err(MoveError::Taken(step.to.path().to_string()));
    }
    let plan = step.clone();
    let id = db.write_blocking(move |tx| write_down(tx, &plan))?;
    if let Err(error) = move_file(&from, &to) {
        db.write_blocking(move |tx| set_state(tx, id, "dropped"))?;
        return Err(MoveError::Failed(format!(
            "cannot move {} to {}: {error}",
            step.from.path(),
            step.to.path()
        )));
    }
    follow_lyrics(step, &from, &to);
    finish(db, folders, id, step.clone())?;
    clean_up_after(folders, &step.from);
    Ok(())
}

/// A picture has no lyrics, though a text file can share its name.
fn follow_lyrics(step: &Move, from: &Path, to: &Path) {
    if step.kind != Kind::Rename || step.file.is_some() {
        lyrics::follow(from, to, step.leaves_lyrics);
    }
}

/// Files a file under another track, and leaves it where it is. All in one go:
/// [`recover`] would take such a move, half done, for a copy to clean up.
fn refile(db: &Db, step: Move) -> Result<(), MoveError> {
    db.write_blocking(move |tx| {
        let id = write_down(tx, &step)?;
        tx.execute(
            "UPDATE file SET track_id = coalesce(?2, track_id) WHERE id = ?1",
            params![step.file, step.track],
        )?;
        if let Spot::Music(path) = &step.to {
            note_change(tx, path, unix_now())?;
        }
        set_state(tx, id, "done")
    })?;
    Ok(())
}

/// Where the case of letters does not count, a file is in its own way when only
/// that changes.
fn is_same_file(step: &Move, from: &Path, to: &Path) -> bool {
    let (Ok(a), Ok(b)) = (fs::metadata(from), fs::metadata(to)) else {
        return false;
    };
    let lower = |spot: &Spot| spot.text().to_lowercase();
    lower(&step.from) == lower(&step.to) && (a.dev(), a.ino(), a.nlink()) == (b.dev(), b.ino(), 1)
}

fn write_down(tx: &Transaction<'_>, step: &Move) -> rusqlite::Result<i64> {
    tx.query_row(
        "INSERT INTO file_op (batch, kind, from_path, to_path, state, file_id, track_id,
                              download_id, reason, created_at)
         VALUES (?1, ?2, ?3, ?4, 'planned', ?5, ?6, ?7, ?8, ?9) RETURNING id",
        params![
            step.batch,
            step.kind.as_str(),
            step.from.text(),
            step.to.text(),
            step.file,
            step.track,
            step.download,
            step.reason,
            unix_now(),
        ],
        |row| row.get(0),
    )
}

fn set_state(tx: &Transaction<'_>, id: i64, state: &str) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE file_op SET state = ?2 WHERE id = ?1",
        params![id, state],
    )?;
    Ok(())
}

/// Saves what a move that has happened means.
fn finish(db: &Db, folders: &Folders, id: i64, step: Move) -> Result<(), MoveError> {
    let size = fs::metadata(folders.full(&step.to)).map_or(0, |details| details.len());
    let size = i64::try_from(size).unwrap_or(i64::MAX);
    // Read before the database is held.
    let arrived = match (&step.kind, &step.to) {
        (Kind::Import | Kind::Restore, Spot::Music(path)) => {
            let file = look_at(&folders.music, path.clone());
            Some(file.map_err(|error| MoveError::Failed(error.to_string()))?)
        }
        _ => None,
    };
    db.write_blocking(move |tx| {
        let now = unix_now();
        for spot in [&step.from, &step.to] {
            if let Spot::Music(path) = spot {
                note_change(tx, path, now)?;
            }
        }
        // A file that is known to be missing from this place is not there.
        if let Spot::Music(path) = &step.to {
            tx.execute(
                "DELETE FROM file WHERE path = ?1 AND id IS NOT ?2",
                params![path.as_str(), step.file],
            )?;
        }
        match step.kind {
            Kind::Import | Kind::Restore => {
                let Some(file) = &arrived else { return Ok(()) };
                index::store_file_as(tx, file, step.track, now)?;
                if let Some(track) = step.track {
                    home::forget_deleted(tx, track)?;
                    folder::arrived(tx, track)?;
                }
                let path = file.path.as_str();
                if let Some(download) = step.download {
                    tx.execute(
                        "UPDATE file SET verify_state = coalesce(d.verify_state, 'unchecked'),
                             verify_reason = d.verify_reason
                         FROM (SELECT * FROM download WHERE id = ?2) AS d WHERE path = ?1",
                        params![path, download],
                    )?;
                }
                tx.execute(
                    "DELETE FROM file WHERE track_id = ?1 AND missing_since IS NOT NULL",
                    [step.track],
                )?;
                if step.kind == Kind::Restore {
                    let from = step.from.path().as_str();
                    tx.execute("DELETE FROM recycled WHERE path = ?1", [from])?;
                } else {
                    let from = step.from.path().as_str();
                    tx.execute("DELETE FROM quarantine WHERE path = ?1", [from])?;
                }
            }
            Kind::Quarantine => {
                tx.execute(
                    "INSERT INTO quarantine (track_id, title, artist, path, source, size, reason,
                                             created_at, import_path, import_size, import_mtime_ns,
                                             import_replaces)
                     SELECT track_id, title, artist, ?2,
                            coalesce('Import folder: ' || import_path,
                                     candidates ->> ('$[' || place || '].user') || ': '
                                         || (candidates ->> ('$[' || place || '].path'))),
                            ?3, ?4, ?5, import_path, import_size, import_mtime_ns,
                            iif(import_path IS NULL, NULL, existing_file_id)
                     FROM download WHERE id = ?1",
                    params![
                        step.download,
                        step.to.path().as_str(),
                        size,
                        step.reason,
                        now
                    ],
                )?;
            }
            Kind::Recycle => {
                tx.execute(
                    "INSERT INTO recycled (track_id, path, original_path, size, format, bitrate,
                                           reason, created_at)
                     SELECT track_id, ?2, path, size, format, bitrate, ?3, ?4
                     FROM file WHERE id = ?1",
                    params![
                        step.file,
                        step.to.path().as_str(),
                        step.reason.as_deref().unwrap_or_default(),
                        now
                    ],
                )?;
                tx.execute("DELETE FROM file WHERE id = ?1", [step.file])?;
            }
            Kind::Rename => {
                tx.execute(
                    "UPDATE file SET path = ?2, track_id = coalesce(?3, track_id),
                         missing_since = NULL WHERE id = ?1",
                    params![step.file, step.to.path().as_str(), step.track],
                )?;
            }
        }
        set_state(tx, id, "done")
    })?;
    Ok(())
}

/// Remembers that the media server has to look at this file's folder.
pub fn note_change(tx: &Transaction<'_>, path: &LibraryPath, now: i64) -> rusqlite::Result<()> {
    let folder = path
        .as_str()
        .rsplit_once('/')
        .map_or("", |(folder, _)| folder);
    tx.execute(
        "INSERT INTO changed_folder (path, changed_at) VALUES (?1, ?2)
         ON CONFLICT (path) DO UPDATE SET changed_at = excluded.changed_at",
        params![folder, now],
    )?;
    Ok(())
}

/// Finishes or drops the moves that a crash interrupted. Run it at the start,
/// before anything else moves files.
pub fn recover(db: &Db, folders: &Folders) -> Result<(), MoveError> {
    let planned: Vec<(i64, Move)> = db.read_blocking(|c| {
        c.prepare(
            "SELECT id, kind, from_path, to_path, batch, file_id, track_id, download_id, reason
             FROM file_op WHERE state = 'planned' ORDER BY id",
        )?
        .query_map([], |row| {
            let spot = |column: usize| -> rusqlite::Result<Spot> {
                Spot::parse(row.get_ref(column)?.as_str()?).map_err(|error| {
                    let kind = rusqlite::types::Type::Text;
                    rusqlite::Error::FromSqlConversionFailure(column, kind, Box::new(error))
                })
            };
            let kind = Kind::parse(row.get_ref(1)?.as_str()?);
            let step = Move {
                kind,
                from: spot(2)?,
                to: spot(3)?,
                batch: row.get(4)?,
                file: row.get(5)?,
                track: row.get(6)?,
                download: row.get(7)?,
                reason: row.get(8)?,
                // Nobody knows any more whether a file was to take its place.
                leaves_lyrics: kind == Kind::Recycle,
            };
            Ok((row.get(0)?, step))
        })?
        .collect()
    })?;
    for (id, step) in planned {
        let (from, to) = (folders.full(&step.from), folders.full(&step.to));
        if let Some(part) = part_path(&to) {
            let _ = fs::remove_file(part);
        }
        // `to` only gets its name once it is complete, so both means that a
        // copy was finished and the original is still to go.
        if to.is_file() {
            if from.is_file() {
                fs::remove_file(&from).map_err(|error| MoveError::Failed(error.to_string()))?;
            }
            tracing::info!(from = %step.from.path(), to = %step.to.path(), "finishing an interrupted move");
            follow_lyrics(&step, &from, &to);
            finish(db, folders, id, step)?;
        } else {
            tracing::info!(from = %step.from.path(), to = %step.to.path(), "dropping an interrupted move");
            db.write_blocking(move |tx| set_state(tx, id, "dropped"))?;
        }
    }
    Ok(())
}

pub(super) fn part_path(to: &Path) -> Option<PathBuf> {
    let name = to.file_name()?.to_str()?;
    // The name can be as long as the file system allows, so only its hash fits.
    let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    Some(to.with_file_name(format!("{PART}{hash:016x}")))
}

/// Moves a file, also between volumes. `to` never exists half-written.
pub(super) fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    match fs::rename(from, to) {
        Err(error) if error.kind() == io::ErrorKind::CrossesDevices => {}
        done => return done,
    }
    let part = part_path(to).ok_or_else(|| io::Error::other("the name is not valid text"))?;
    let copied = copy_checked(from, &part).and_then(|()| fs::rename(&part, to));
    if let Err(error) = copied {
        let _ = fs::remove_file(&part);
        return Err(error);
    }
    fs::remove_file(from)
}

/// Copies a file and reads both back to compare them.
pub fn copy_checked(from: &Path, to: &Path) -> io::Result<()> {
    fs::copy(from, to)?;
    let copy = File::open(to)?;
    copy.sync_all()?;
    let (mut a, mut b) = (
        io::BufReader::new(File::open(from)?),
        io::BufReader::new(copy),
    );
    let (mut left, mut right) = (vec![0; 64 * 1024], vec![0; 64 * 1024]);
    loop {
        let count = a.read(&mut left)?;
        if count == 0 {
            let is_same_length = b.read(&mut right)? == 0;
            return if is_same_length {
                Ok(())
            } else {
                Err(io::Error::other("the copy differs from the original"))
            };
        }
        b.read_exact(&mut right[..count])?;
        if left[..count] != right[..count] {
            return Err(io::Error::other("the copy differs from the original"));
        }
    }
}

/// Removes the folders that the move left empty.
fn clean_up_after(folders: &Folders, from: &Spot) {
    if let Spot::Music(path) = from {
        remove_empty_folders(&folders.music, path.as_str());
    }
}

/// Removes the folders above a file that is gone, up to `root`, if they are
/// empty.
pub fn remove_empty_folders(root: &Path, path: &str) {
    let mut folder = path;
    while let Some((parent, _)) = folder.rsplit_once('/') {
        // Fails on the first one that still holds something, which is meant.
        if fs::remove_dir(root.join(parent)).is_err() {
            return;
        }
        folder = parent;
    }
}

/// A free name in the work folder for this library file or download.
fn spare(folders: &Folders, group: &str, name: &str) -> Result<Spot, MoveError> {
    let name = name.rsplit('/').next().unwrap_or(name);
    let mut count = unix_now();
    loop {
        let spot = Spot::work(&format!("{group}/{count}/{name}"))?;
        let full = folders.full(&spot);
        if !full.parent().is_some_and(Path::exists) {
            return Ok(spot);
        }
        count += 1;
    }
}

/// The path itself, or with "(2)" if another file has it.
pub fn free_place(folders: &Folders, path: &LibraryPath, ending: &str) -> Result<Spot, MoveError> {
    let bare = path.as_str().strip_suffix(ending).unwrap_or(path.as_str());
    let bare = bare.trim_end_matches('.');
    let mut spot = Spot::Music(path.clone());
    let mut count = 2;
    while folders.full(&spot).symlink_metadata().is_ok() {
        spot = Spot::music(&format!("{bare} ({count}).{ending}"))?;
        count += 1;
    }
    Ok(spot)
}

/// Puts a library file into the recycle bin, with its lyrics. The heir is the
/// library file that takes its place, and gets a copy of them.
pub fn recycle(
    db: &Db,
    folders: &Folders,
    file: i64,
    reason: &str,
    batch: Option<i64>,
    heir: Option<&LibraryPath>,
) -> Result<(), MoveError> {
    let found: Option<(String, Option<i64>)> = db.read_blocking(move |c| {
        let sql = "SELECT path, track_id FROM file WHERE id = ?1";
        c.query_row(sql, [file], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()
    })?;
    let Some((path, track)) = found else {
        return Ok(());
    };
    let mut step = Move::new(
        Kind::Recycle,
        Spot::music(&path)?,
        spare(folders, RECYCLED, &path)?,
    );
    step.file = Some(file);
    step.track = track;
    step.batch = batch;
    step.reason = Some(reason.to_owned());
    if let Some(heir) = heir {
        let (old, new) = (folders.full(&step.from), folders.music.join(heir.as_str()));
        step.leaves_lyrics = old.with_extension("") == new.with_extension("");
        if !step.leaves_lyrics {
            lyrics::hand_on(&old, &new);
        }
    }
    carry_out(db, folders, &step)
}

/// Puts a recycled file back where it was.
pub fn restore(db: &Db, folders: &Folders, recycled: i64) -> Result<(), MoveError> {
    let found: Option<(String, String, Option<i64>)> = db.read_blocking(move |c| {
        let sql = "SELECT path, original_path, track_id FROM recycled WHERE id = ?1";
        c.query_row(sql, [recycled], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()
    })?;
    let Some((path, original, track)) = found else {
        return Err(MoveError::Gone("it is no longer in the recycle bin".into()));
    };
    let mut step = Move::new(Kind::Restore, Spot::work(&path)?, Spot::music(&original)?);
    step.track = track;
    carry_out(db, folders, &step)?;
    follow_restored(db, &path, &original)?;
    remove_work_folder(folders, &path);
    Ok(())
}

/// A restored file gets a new number. Earlier moves of it have to know that,
/// or they could not be undone.
fn follow_restored(db: &Db, recycled: &str, original: &str) -> Result<(), MoveError> {
    let work = Spot::work(recycled)?.text();
    let original = original.to_owned();
    db.write_blocking(move |tx| {
        let sql = "SELECT file_id FROM file_op WHERE kind = 'recycle' AND to_path = ?1
                   ORDER BY id DESC LIMIT 1";
        let old: Option<i64> = tx
            .query_row(sql, [work], |row| row.get(0))
            .optional()?
            .flatten();
        let sql = "SELECT id FROM file WHERE path = ?1";
        let new: Option<i64> = tx.query_row(sql, [original], |row| row.get(0)).optional()?;
        let (Some(old), Some(new)) = (old, new) else {
            return Ok(());
        };
        tx.execute(
            "UPDATE plan_change SET file_id = ?2 WHERE file_id = ?1",
            [old, new],
        )?;
        tx.execute(
            "UPDATE file_op SET file_id = ?2 WHERE file_id = ?1",
            [old, new],
        )?;
        Ok(())
    })?;
    Ok(())
}

/// Puts a held download aside.
pub fn quarantine(
    db: &Db,
    folders: &Folders,
    download: i64,
    held: &str,
    name: &str,
    reason: &str,
) -> Result<(), MoveError> {
    let mut step = Move::new(
        Kind::Quarantine,
        Spot::work(held)?,
        spare(folders, QUARANTINE, name)?,
    );
    step.download = Some(download);
    step.reason = Some(reason.to_owned());
    carry_out(db, folders, &step)
}

/// Which of the app's own lists of files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bin {
    Quarantine,
    Recycled,
}

/// Deletes one file from the quarantine or the recycle bin, for good.
pub fn delete(db: &Db, folders: &Folders, bin: Bin, id: i64) -> Result<(), MoveError> {
    let (select, remove) = match bin {
        Bin::Quarantine => (
            "SELECT path FROM quarantine WHERE id = ?1",
            "DELETE FROM quarantine WHERE id = ?1",
        ),
        Bin::Recycled => (
            "SELECT path FROM recycled WHERE id = ?1",
            "DELETE FROM recycled WHERE id = ?1",
        ),
    };
    let path: Option<String> =
        db.read_blocking(move |c| c.query_row(select, [id], |row| row.get(0)).optional())?;
    let Some(path) = path else {
        return Ok(());
    };
    let full = folders.full(&Spot::work(&path)?);
    match fs::remove_file(&full) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            return Err(MoveError::Failed(error.to_string()));
        }
        _ => {}
    }
    lyrics::remove(&full);
    remove_work_folder(folders, &path);
    db.write_blocking(move |tx| tx.execute(remove, [id]))?;
    Ok(())
}

/// Each file in the bins has a folder of its own.
fn remove_work_folder(folders: &Folders, path: &str) {
    if let Some((folder, _)) = path.rsplit_once('/') {
        let _ = fs::remove_dir(folders.work().join(folder));
    }
}

/// Empties both bins of what has been there for this long.
pub fn delete_older(db: &Db, folders: &Folders, seconds: i64) -> Result<(), MoveError> {
    let before = unix_now() - seconds;
    for (bin, sql) in [
        (
            Bin::Quarantine,
            "SELECT id FROM quarantine WHERE created_at < ?1",
        ),
        (
            Bin::Recycled,
            "SELECT id FROM recycled WHERE created_at < ?1",
        ),
    ] {
        let old: Vec<i64> = db.read_blocking(move |c| {
            c.prepare(sql)?
                .query_map([before], |row| row.get(0))?
                .collect()
        })?;
        for id in old {
            delete(db, folders, bin, id)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_checked_copy_is_the_same_and_leaves_no_half_file() {
        let root = tempfile::tempdir().unwrap();
        let (a, b) = (root.path().join("a"), root.path().join("b"));
        let content: Vec<u8> = (0..200_000_u32).map(|n| (n % 251) as u8).collect();
        fs::write(&a, &content).unwrap();
        copy_checked(&a, &b).unwrap();
        assert_eq!(fs::read(&b).unwrap(), content);
        assert!(copy_checked(&root.path().join("gone"), &b).is_err());
    }
}
