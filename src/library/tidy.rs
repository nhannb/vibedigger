//! The library tasks: rename files, correct tags, recycle surplus copies, move
//! songs to the edition that is being completed, and find missing lyrics.
//!
//! Each task first writes down every change that it would make. Applying the
//! plan does exactly those that are chosen, and leaves alone every file that
//! changed since.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use super::folder::{self, Holders, Values};
use super::home::home_of;
use super::lyrics;
use super::moves::{self, Folders, Kind, Move, MoveError, Spot, note_change, recycle};
use super::scan::{look_at, stamp, unix_now};
use super::sheet::{Sheet, correct_tags, write_tags};
use super::tags;
use crate::contracts::LibraryPath;
use crate::db::{Db, DbError};
use crate::preferences::Preferences;
use crate::rules::quality::Quality;

/// Files looked at in one go, between two looks at the database.
const BATCH: usize = 200;
/// Copies of one song differ by less than this.
const SAME_LENGTH_MS: i64 = 3000;
/// Songs that no service knew are listed again after this.
const LYRICS_AGAIN: i64 = 90 * 24 * 60 * 60;
const TAKEN: &str = "Another file has this name";
const FOLDER_TAKEN: &str = "Another album has this folder";
const UNREADABLE: &str = "A song in this folder cannot be read";
const WITH_FOLDER: &str = "Another file of this folder cannot move";
const FOREIGN: &str = "This file is in another album's folder, so it is left as it is";
const PICTURES: [&str; 8] = ["bmp", "gif", "jpeg", "jpg", "png", "tif", "tiff", "webp"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Task {
    // In the order in which they build on each other.
    Merge,
    Duplicates,
    Retag,
    Rename,
    Lyrics,
}

impl Task {
    pub const ALL: [Self; 5] = [
        Self::Merge,
        Self::Duplicates,
        Self::Retag,
        Self::Rename,
        Self::Lyrics,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Duplicates => "duplicates",
            Self::Retag => "retag",
            Self::Rename => "rename",
            Self::Lyrics => "lyrics",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|task| task.as_str() == text)
    }
}

/// A tag's name, what the file says, and what it should say.
pub type TagChange = (String, String, String);

/// A file of the library, as the database knows it.
#[derive(Debug, Clone)]
struct Known {
    id: i64,
    path: String,
    size: i64,
    mtime_ns: i64,
    track: i64,
}

const KNOWN: &str = "file.id, file.path, file.size, file.mtime_ns, file.track_id";

fn known(row: &rusqlite::Row<'_>) -> rusqlite::Result<Known> {
    Ok(Known {
        id: row.get(0)?,
        path: row.get(1)?,
        size: row.get(2)?,
        mtime_ns: row.get(3)?,
        track: row.get(4)?,
    })
}

struct Change {
    file: Known,
    to: Option<String>,
    track: Option<i64>,
    tags: Vec<TagChange>,
    keeps: Option<String>,
    note: Option<String>,
    is_chosen: bool,
    /// A picture that goes with the songs of its folder, and not a song.
    is_picture: bool,
    /// Zero if it can be made. Two while that depends on other changes.
    blocked: u8,
    /// The stored folder whose changes are ticked together.
    folder: Option<i64>,
    /// Where the folder is, and where the change takes it.
    folder_from: Option<String>,
    folder_to: Option<String>,
}

impl Change {
    fn new(file: Known) -> Self {
        Self {
            file,
            to: None,
            track: None,
            tags: Vec::new(),
            keeps: None,
            note: None,
            is_chosen: true,
            is_picture: false,
            blocked: 0,
            folder: None,
            folder_from: None,
            folder_to: None,
        }
    }

    fn store(&self, tx: &Transaction<'_>, plan: i64) -> rusqlite::Result<()> {
        let tags = (!self.tags.is_empty()).then(|| serde_json::json!(self.tags).to_string());
        tx.prepare_cached(
            "INSERT INTO plan_change (plan_id, file_id, path, size, mtime_ns, to_path, old_track,
                                      new_track, tags, keeps, note, is_chosen, kind, is_blocked,
                                      folder_id, folder_from, folder_to)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        )?
        .execute(params![
            plan,
            self.file.id,
            self.file.path,
            self.file.size,
            self.file.mtime_ns,
            self.to,
            (!self.is_picture).then_some(self.file.track),
            self.track,
            tags,
            self.keeps,
            self.note,
            self.is_chosen,
            if self.is_picture { "picture" } else { "song" },
            self.blocked,
            self.folder,
            self.folder_from,
            self.folder_to,
        ])?;
        Ok(())
    }
}

/// An applied plan with files that can still go back.
#[derive(Serialize)]
pub struct Run {
    pub id: i64,
    pub task: String,
    pub applied_at: i64,
    /// Moves that have not been taken back.
    pub files: i64,
    /// The folder of the first of them, and how many folders there are.
    pub album: String,
    pub albums: usize,
}

/// The runs that can be undone, the one that moved files last first. They are
/// undone in this order, since a later run can have moved an earlier one's files.
pub fn runs(c: &Connection) -> rusqlite::Result<Vec<Run>> {
    let mut runs: Vec<Run> = c
        .prepare_cached(
            "SELECT plan.id, task, coalesce(applied_at, plan.created_at), count(*)
             FROM plan JOIN file_op ON batch = plan.id AND file_op.state = 'done'
             WHERE plan.state = 'done'
             GROUP BY plan.id ORDER BY max(file_op.id) DESC LIMIT 10",
        )?
        .query_map([], |row| {
            Ok(Run {
                id: row.get(0)?,
                task: row.get(1)?,
                applied_at: row.get(2)?,
                files: row.get(3)?,
                album: String::new(),
                albums: 0,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    // Where the files went, or where the recycled ones were.
    let mut paths = c.prepare_cached(
        "SELECT iif(kind = 'recycle', from_path, to_path) FROM file_op
         WHERE batch = ?1 AND state = 'done' ORDER BY id",
    )?;
    for run in &mut runs {
        let mut folders = HashSet::new();
        let mut rows = paths.query([run.id])?;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            // The first part says which of the app's folders it is in.
            let path = path.split_once('/').map_or("", |(_, path)| path);
            let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
            if folders.is_empty() {
                run.album = folder.rsplit('/').next().unwrap_or_default().to_owned();
            }
            folders.insert(folder.to_owned());
        }
        run.albums = folders.len();
    }
    Ok(runs)
}

/// Starts a plan in place of the task's last one that was not used.
pub fn begin(tx: &Transaction<'_>, task: Task) -> rusqlite::Result<i64> {
    // A later plan can get the same number, so its moves must not be taken for these.
    tx.execute(
        "UPDATE file_op SET batch = NULL WHERE batch IN
             (SELECT id FROM plan WHERE task = ?1 AND state IN ('making', 'ready'))",
        [task.as_str()],
    )?;
    tx.execute(
        "DELETE FROM plan WHERE task = ?1 AND state IN ('making', 'ready')",
        [task.as_str()],
    )?;
    tx.query_row(
        "INSERT INTO plan (task, state, created_at) VALUES (?1, 'making', ?2) RETURNING id",
        params![task.as_str(), unix_now()],
        |row| row.get(0),
    )
}

/// Fills in a plan. Call it from a blocking thread.
pub fn make(db: &Db, folders: &Folders, plan: i64, task: Task) -> Result<(), DbError> {
    fill(db, folders, plan, task, false)
}

/// The same for a task that runs on its own, which never moves a stored folder.
pub fn make_automatic(db: &Db, folders: &Folders, plan: i64, task: Task) -> Result<(), DbError> {
    fill(db, folders, plan, task, true)
}

fn fill(
    db: &Db,
    folders: &Folders,
    plan: i64,
    task: Task,
    is_automatic: bool,
) -> Result<(), DbError> {
    match task {
        Task::Rename => plan_names(db, folders, plan, is_automatic)?,
        Task::Retag => plan_tags(db, folders, plan)?,
        Task::Duplicates => plan_duplicates(db, plan)?,
        Task::Merge => plan_merges(db, folders, plan)?,
        Task::Lyrics => plan_lyrics(db, folders, plan)?,
    }
    db.write_blocking(move |tx| {
        tx.execute("UPDATE plan SET state = 'ready' WHERE id = ?1", [plan])
    })?;
    Ok(())
}

/// The next files with a song that are in place, by path.
fn files_after(c: &Connection, path: &str) -> rusqlite::Result<Vec<Known>> {
    c.prepare_cached(&format!(
        "SELECT {KNOWN} FROM file WHERE path > ?1 AND track_id IS NOT NULL
             AND missing_since IS NULL AND read_error IS NULL ORDER BY path LIMIT {BATCH}"
    ))?
    .query_map([path], known)?
    .collect()
}

fn ending(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.rsplit_once('.').map_or("", |(_, ending)| ending)
}

/// Names that will be in use. Only their hashes, since a library can hold
/// 100,000 files. Without regard to case, as some file systems do it.
#[derive(Default)]
struct Names(HashSet<u64>);

impl Names {
    fn hash(path: &str) -> u64 {
        let mut hasher = DefaultHasher::new();
        folder::disk_key(path).hash(&mut hasher);
        hasher.finish()
    }

    fn take(&mut self, path: &str) -> bool {
        self.0.insert(Self::hash(path))
    }
}

/// Whether the file has the name that it should have, perhaps with a number.
fn is_named(path: &str, stem: &str) -> bool {
    let bare = path.rsplit_once('.').map_or(path, |(bare, _)| bare);
    bare.strip_prefix(stem).is_some_and(|rest| {
        let number = rest.strip_prefix(" (").and_then(|r| r.strip_suffix(')'));
        rest.is_empty() || number.is_some_and(|n| n.parse::<u32>().is_ok())
    })
}

/// Where a rename takes a file: its path without an ending, the album that
/// would hold the folder there, and the stored folder with where it is and
/// where it goes.
struct Target {
    stem: String,
    family: i64,
    folder: Option<(i64, String, String)>,
}

/// What is looked up once for all files of a rename.
struct Naming {
    template: String,
    keeps_folders: bool,
    holders: Holders,
    /// The stored folder of each album, and which family it is of.
    albums: HashMap<i64, (i64, Option<folder::Found>)>,
    values: HashMap<i64, Option<Values>>,
}

/// The year that a folder's name has, for files that have none.
fn year_in(folder: &str, template: &str, sheet: &Sheet) -> Option<String> {
    let years = folder.rsplit('/').flat_map(|part| {
        part.split(|c: char| !c.is_ascii_digit())
            .filter(|run| run.len() == 4 && (run.starts_with("19") || run.starts_with("20")))
    });
    let mut fallback = None;
    for year in years {
        let mut dated = sheet.clone();
        dated.date = Some(year.to_owned());
        if folder::name(template, &dated) == folder {
            return dated.date;
        }
        if !sheet.album.contains(year) {
            fallback = fallback.or(dated.date);
        }
    }
    fallback
}

/// A stored folder's name and values come from what its files say, not from
/// what the services say by now.
fn targets(
    db: &Db,
    music: &Path,
    files: Vec<Known>,
    naming: &mut Naming,
) -> Result<Vec<(Known, Target)>, DbError> {
    let seen: HashSet<i64> = naming.albums.keys().copied().collect();
    let (found, albums) = db.read_blocking(move |c| {
        let mut albums = HashMap::new();
        let mut found = Vec::with_capacity(files.len());
        for file in files {
            let sheet = Sheet::of_track(c, file.track)?.unwrap_or_default();
            let album: i64 = c
                .prepare_cached("SELECT album_id FROM track WHERE id = ?1")?
                .query_row([file.track], |row| row.get(0))?;
            if !seen.contains(&album) && !albums.contains_key(&album) {
                let one = (folder::family(c, album)?, folder::stored(c, album)?);
                albums.insert(album, one);
            }
            found.push((file, sheet, album));
        }
        Ok((found, albums))
    })?;
    naming.albums.extend(albums);
    let template = naming.template.as_str();
    let mut targets = Vec::with_capacity(found.len());
    for (file, sheet, album) in found {
        let Some((family, stored)) = naming.albums.get(&album) else {
            continue;
        };
        let family = *family;
        let stored = stored.as_ref().and_then(|f| f.id.map(|id| (id, f)));
        let current = folder::folder_of(&file.path, template);
        let target = match stored {
            Some((id, found)) => {
                let values = match naming.values.get(&id) {
                    Some(values) => values.clone(),
                    None => {
                        let values = folder::values(db, music, found)?;
                        naming.values.insert(id, values.clone());
                        values
                    }
                };
                let mut sheet = values.map_or_else(|| sheet.clone(), |v| sheet.in_folder(&v));
                if sheet.date.is_none() {
                    sheet.date = year_in(&found.path, template, &sheet);
                }
                let below = folder::below(template, &sheet);
                let (stem, into) = if naming.keeps_folders {
                    (folder::join(&found.path, &below), found.path.clone())
                } else if folder::has_album_folders(template) {
                    let name = folder::name(template, &sheet);
                    let into = naming
                        .holders
                        .keeps_number(&found.path, &name, family)
                        .map_or(name, str::to_owned);
                    (folder::join(&into, &below), into)
                } else {
                    // No folder is the album's after this.
                    (sheet.path(template), String::new())
                };
                Target {
                    stem,
                    family,
                    folder: Some((id, found.path.clone(), into)),
                }
            }
            None => {
                let name = folder::name(template, &sheet);
                let kept =
                    current.and_then(|current| naming.holders.keeps_number(current, &name, family));
                let stem = match kept {
                    Some(kept) => folder::join(kept, &folder::below(template, &sheet)),
                    None => sheet.path(template),
                };
                Target {
                    stem,
                    family,
                    folder: None,
                }
            }
        };
        targets.push((file, target));
    }
    Ok(targets)
}

fn plan_names(db: &Db, folders: &Folders, plan: i64, keeps_folders: bool) -> Result<(), DbError> {
    let template = db.read_blocking(Preferences::load)?.template;
    let mut names = Names::default();
    // Files that keep their names come first, so that no other gets them.
    // Files that nobody knows the song of keep theirs too.
    let unnamed: Vec<String> = db.read_blocking(|c| {
        c.prepare(
            "SELECT path FROM file WHERE missing_since IS NULL
                 AND (track_id IS NULL OR read_error IS NOT NULL)",
        )?
        .query_map([], |row| row.get(0))?
        .collect()
    })?;
    // Folders that cannot move as a whole.
    let mut unreadable = HashSet::new();
    for path in &unnamed {
        names.take(path);
        if let Some(folder) = folder::folder_of(path, &template) {
            unreadable.insert(folder.to_owned());
        }
    }
    drop(unnamed);
    let owned = template.clone();
    let (holders, stored): (Holders, Vec<(String, i64)>) = db.read_blocking(move |c| {
        let stored = c
            .prepare("SELECT path, id FROM album_folder")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok((Holders::load(c, &owned)?, stored))
    })?;
    // The stored folder that goes to a place. Two never go to one.
    let mut taken_folders: HashMap<String, i64> = stored
        .into_iter()
        .map(|(path, id)| (folder::disk_key(&path), id))
        .collect();
    let mut naming = Naming {
        template,
        keeps_folders,
        holders,
        albums: HashMap::new(),
        values: HashMap::new(),
    };
    for is_first in [true, false] {
        let mut after = String::new();
        loop {
            let from = after;
            let files = db.read_blocking(move |c| files_after(c, &from))?;
            let Some(last) = files.last() else { break };
            after = last.path.clone();
            let mut changes = Vec::new();
            for (file, target) in targets(db, &folders.music, files, &mut naming)? {
                if is_named(&file.path, &target.stem) {
                    if is_first {
                        names.take(&file.path);
                    }
                    continue;
                } else if is_first {
                    continue;
                }
                let to = format!("{}.{}", target.stem, ending(&file.path));
                // Only the case of letters changes, so it is in its own way.
                let is_self = folder::disk_key(&to) == folder::disk_key(&file.path);
                let mut change = Change::new(file);
                if !names.take(&to) && !is_self {
                    change.blocked = 1;
                    change.note = Some(TAKEN.into());
                } else if !is_self && folders.music.join(&to).symlink_metadata().is_ok() {
                    // Unless that file moves away.
                    change.blocked = 2;
                }
                // Into another folder, which no other album may have.
                let new = folder::folder_of(&to, &naming.template).filter(|new| {
                    let old = folder::folder_of(&change.file.path, &naming.template);
                    let own = target.folder.as_ref().map(|(_, from, _)| from.as_str());
                    old != Some(*new) && own != Some(*new)
                });
                if new.is_some_and(|new| !naming.holders.claim(new, target.family)) {
                    change.blocked = 1;
                    change.note = Some(FOLDER_TAKEN.into());
                }
                if let Some((id, from, into)) = target.folder {
                    if from != into && unreadable.contains(&from) {
                        change.blocked = 1;
                        change.note = Some(UNREADABLE.into());
                    }
                    if from != into
                        && !into.is_empty()
                        && *taken_folders.entry(folder::disk_key(&into)).or_insert(id) != id
                    {
                        change.blocked = 1;
                        change.note = Some(FOLDER_TAKEN.into());
                    }
                    change.folder = Some(id);
                    change.folder_from = Some(from);
                    change.folder_to = Some(into);
                }
                change.to = Some(to);
                changes.push(change);
            }
            store(db, plan, changes)?;
        }
    }
    block(db, plan)?;
    // Moving pictures on its own would change more than the upgrade left on,
    // and a folder that is not one album's is no place for them.
    if keeps_folders || !folder::has_album_folders(&naming.template) {
        return Ok(());
    }
    plan_pictures(db, folders, plan, &naming.template, &mut names)
}

/// Leaves unticked what cannot be made: a change to a name that stays in use,
/// and with it the rest of a folder that would be split.
fn block(db: &Db, plan: i64) -> Result<(), DbError> {
    db.write_blocking(move |tx| {
        tx.execute(
            "UPDATE plan_change SET is_blocked = 1 WHERE plan_id = ?1 AND is_blocked = 2
                 AND to_path NOT IN (SELECT path FROM plan_change WHERE plan_id = ?1)",
            [plan],
        )?;
        loop {
            let waiting = tx.execute(
                "UPDATE plan_change SET is_blocked = 1
                 WHERE plan_id = ?1 AND is_blocked != 1 AND to_path IN
                     (SELECT path FROM plan_change WHERE plan_id = ?1 AND is_blocked = 1)",
                [plan],
            )?;
            let together = tx.execute(
                "UPDATE plan_change SET is_blocked = 1, note = coalesce(note, ?2)
                 WHERE plan_id = ?1 AND is_blocked != 1 AND folder_id IN
                     (SELECT folder_id FROM plan_change WHERE plan_id = ?1 AND is_blocked = 1
                          AND folder_from IS NOT folder_to)",
                params![plan, WITH_FOLDER],
            )?;
            if waiting + together == 0 {
                break;
            }
        }
        tx.execute(
            "UPDATE plan_change SET is_blocked = 0 WHERE plan_id = ?1 AND is_blocked = 2",
            [plan],
        )?;
        tx.execute(
            "UPDATE plan_change SET is_chosen = 0, note = coalesce(note, ?2)
             WHERE plan_id = ?1 AND is_blocked = 1",
            params![plan, TAKEN],
        )
    })?;
    Ok(())
}

/// What lies below a folder: how many songs, and which pictures.
struct Holds {
    songs: usize,
    /// Their paths below the folder.
    pictures: Vec<String>,
}

fn holds(music: &Path, folder: &str) -> Holds {
    let mut holds = Holds {
        songs: 0,
        pictures: Vec::new(),
    };
    let mut open = vec![String::new()];
    while let Some(below) = open.pop() {
        let here = music.join(folder).join(&below);
        for entry in fs::read_dir(here).into_iter().flatten().flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') || name == "@eaDir" {
                continue;
            }
            let path = folder::join(&below, &name);
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                open.push(path);
            } else if tags::is_audio(&name) {
                holds.songs += 1;
            } else if kind.is_file()
                && PICTURES.contains(&ending(&name).to_ascii_lowercase().as_str())
            {
                // A link stays, since it may point from where it is.
                holds.pictures.push(path);
            }
        }
    }
    holds.pictures.sort();
    holds
}

/// A folder's pictures go along when all its songs leave for one folder.
fn plan_pictures(
    db: &Db,
    folders: &Folders,
    plan: i64,
    template: &str,
    names: &mut Names,
) -> Result<(), DbError> {
    struct Leaving {
        songs: usize,
        /// None if they go to several places.
        to: Option<String>,
        folder: Option<i64>,
    }
    let owned = template.to_owned();
    let leaving: BTreeMap<String, Leaving> = db.read_blocking(move |c| {
        let mut leaving: BTreeMap<String, Leaving> = BTreeMap::new();
        let mut statement = c.prepare(
            "SELECT path, to_path, folder_id FROM plan_change
             WHERE plan_id = ?1 AND kind = 'song' AND is_blocked = 0",
        )?;
        let mut rows = statement.query([plan])?;
        while let Some(row) = rows.next()? {
            let (path, to): (String, String) = (row.get(0)?, row.get(1)?);
            let Some(from) = folder::folder_of(&path, &owned) else {
                continue;
            };
            let to = folder::folder_of(&to, &owned).map(str::to_owned);
            let folder = row.get(2)?;
            let one = leaving.entry(from.to_owned()).or_insert_with(|| Leaving {
                songs: 0,
                to: to.clone(),
                folder,
            });
            one.songs += 1;
            if one.to != to {
                one.to = None;
            }
        }
        Ok(leaving)
    })?;
    for (from, one) in leaving {
        let (inside, _) = folder::range(&from);
        let Some(to) = one.to.filter(|to| *to != from && !to.starts_with(&inside)) else {
            continue;
        };
        let holds = holds(&folders.music, &from);
        if holds.songs != one.songs {
            continue;
        }
        let mut changes = Vec::new();
        for picture in holds.pictures {
            let path = folder::join(&from, &picture);
            let Ok(details) = fs::metadata(folders.music.join(&path)) else {
                continue;
            };
            let (size, mtime_ns) = stamp(&details);
            let target = folder::join(&to, &picture);
            let is_taken = (!names.take(&target)
                || folders.music.join(&target).symlink_metadata().is_ok())
                && folder::disk_key(&target) != folder::disk_key(&path);
            changes.push(Change {
                to: Some(target),
                is_picture: true,
                blocked: u8::from(is_taken),
                is_chosen: !is_taken,
                note: is_taken.then(|| TAKEN.into()),
                folder: one.folder,
                folder_from: Some(from.clone()),
                folder_to: Some(to.clone()),
                ..Change::new(Known {
                    id: 0,
                    path,
                    size,
                    mtime_ns,
                    track: 0,
                })
            });
        }
        store(db, plan, changes)?;
    }
    Ok(())
}

fn store(db: &Db, plan: i64, changes: Vec<Change>) -> Result<(), DbError> {
    if changes.is_empty() {
        return Ok(());
    }
    db.write_blocking(move |tx| changes.iter().try_for_each(|change| change.store(tx, plan)))
}

/// Files without lyrics beside them, unless the services had none lately.
fn plan_lyrics(db: &Db, folders: &Folders, plan: i64) -> Result<(), DbError> {
    let mut after = String::new();
    loop {
        let from = after;
        let (last, files) = db.read_blocking(move |c| {
            let files = files_after(c, &from)?;
            let last = files.last().map(|file| file.path.clone());
            let before = unix_now() - LYRICS_AGAIN;
            let mut is_settled = c.prepare_cached(
                "SELECT EXISTS (SELECT 1 FROM lyrics WHERE track_id = ?1
                     AND (state IN ('wanted', 'instrumental')
                          OR state = 'none' AND checked_at > ?2))",
            )?;
            let mut open = Vec::new();
            for file in files {
                if !is_settled.query_row([file.track, before], |row| row.get::<_, bool>(0))? {
                    open.push(file);
                }
            }
            Ok((last, open))
        })?;
        let Some(last) = last else { return Ok(()) };
        after = last;
        let bare = files.into_iter().filter(|file| {
            let full = folders.music.join(&file.path);
            full.is_file() && lyrics::beside(&full).is_empty()
        });
        store(db, plan, bare.map(Change::new).collect())?;
    }
}

/// What Correct tags has to say about a file.
enum Expected {
    /// No provider lists its album.
    Nothing,
    /// It lies in the stored folder of another album.
    Foreign,
    /// What its tags should say, and the stored folder that it lies in.
    Tags(Box<Sheet>, Option<i64>),
}

/// In a stored folder, the album tags are those that the services give the
/// edition with the most files there, so that the folder stays one album.
fn expected(c: &Connection, path: &str, track: i64, template: &str) -> rusqlite::Result<Expected> {
    let folder = folder::containing(c, path, template)?;
    if let Some(folder) = folder {
        let album = c.query_row("SELECT album_id FROM track WHERE id = ?1", [track], |row| {
            row.get(0)
        })?;
        if !folder::belongs(c, album, folder)? {
            return Ok(Expected::Foreign);
        }
    }
    if !is_listed(c, track)? {
        return Ok(Expected::Nothing);
    }
    let Some(mut sheet) = Sheet::of_track(c, track)? else {
        return Ok(Expected::Nothing);
    };
    if let Some(folder) = folder {
        let main = c
            .prepare_cached(
                "SELECT album.title, artist.name, artist.mbid, release_date
                 FROM album JOIN artist ON artist.id = artist_id
                     LEFT JOIN track ON album_id = album.id
                     LEFT JOIN file ON track_id = track.id AND missing_since IS NULL
                 WHERE folder_id = ?1 AND source IS NOT NULL AND songs_checked_at IS NOT NULL
                 GROUP BY album.id ORDER BY count(file.id) DESC, album.id LIMIT 1",
            )?
            .query_row([folder], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .optional()?;
        if let Some((album, artist, mbid, date)) = main {
            sheet.album = album;
            sheet.album_artist = artist;
            sheet.album_artist_mbid = mbid;
            sheet.date = date;
        }
    }
    Ok(Expected::Tags(Box::new(sheet), folder))
}

/// Only albums that a provider lists. For the others, the tags are all that
/// is known.
fn plan_tags(db: &Db, folders: &Folders, plan: i64) -> Result<(), DbError> {
    let template = db.read_blocking(Preferences::load)?.template;
    let mut after = String::new();
    loop {
        let (from, template) = (after, template.clone());
        let (last, files) = db.read_blocking(move |c| {
            let files = files_after(c, &from)?;
            let last = files.last().map(|file| file.path.clone());
            let mut open = Vec::new();
            for file in files {
                let expected = expected(c, &file.path, file.track, &template)?;
                open.push((file, expected));
            }
            Ok((last, open))
        })?;
        let Some(last) = last else { return Ok(()) };
        after = last;
        let changes = files
            .into_iter()
            .filter_map(|(file, expected)| match expected {
                Expected::Nothing => None,
                Expected::Foreign => Some(Change {
                    note: Some(FOREIGN.into()),
                    is_chosen: false,
                    blocked: 1,
                    ..Change::new(file)
                }),
                Expected::Tags(sheet, folder) => {
                    let tags = tag_changes(folders, &file, &sheet).ok()?;
                    (!tags.is_empty()).then(|| Change {
                        tags,
                        folder,
                        ..Change::new(file)
                    })
                }
            });
        store(db, plan, changes.collect())?;
    }
}

fn is_listed(c: &Connection, track: i64) -> rusqlite::Result<bool> {
    c.prepare_cached(
        "SELECT source IS NOT NULL AND songs_checked_at IS NOT NULL
         FROM track JOIN album ON album.id = album_id WHERE track.id = ?1",
    )?
    .query_row([track], |row| row.get(0))
}

/// What the file's tags say now, against what they should say.
fn tag_changes(folders: &Folders, file: &Known, sheet: &Sheet) -> Result<Vec<TagChange>, String> {
    let read = unchanged(folders, file)?;
    let (_, tags) = read.content?;
    let differences = sheet.differences(&tags);
    Ok(differences
        .into_iter()
        .map(|(name, is, should)| (name.to_owned(), is, should))
        .collect())
}

/// Reads the file again, if it is still the one that is known.
fn unchanged(folders: &Folders, file: &Known) -> Result<super::index::ReadFile, String> {
    let path = LibraryPath::new(&file.path).map_err(|error| error.to_string())?;
    let read = look_at(&folders.music, path).map_err(|error| error.to_string())?;
    if (read.size, read.mtime_ns) == (file.size, file.mtime_ns) {
        Ok(read)
    } else {
        Err("The file changed since the preview".into())
    }
}

struct Copy {
    song: i64,
    file: Known,
    length: Option<i64>,
    /// Better qualities come first.
    order: (usize, i64),
    is_verified: bool,
    is_home: bool,
    album: String,
    label: String,
    allow_copies: bool,
}

fn plan_duplicates(db: &Db, plan: i64) -> Result<(), DbError> {
    let mut after = i64::MIN;
    loop {
        // One song at a time would be slow, and all of them would be large.
        let from = after;
        let copies: Vec<Copy> = db.read_blocking(move |c| {
            let preferences = Preferences::load(c)?;
            c.prepare_cached(&format!(
                "WITH song AS (
                     SELECT coalesce(song_id, track.id) AS key FROM track
                     JOIN file ON file.track_id = track.id
                     WHERE missing_since IS NULL AND read_error IS NULL
                         AND coalesce(song_id, track.id) > ?1
                     GROUP BY key HAVING count(*) > 1 ORDER BY key LIMIT {BATCH})
                 SELECT {KNOWN}, song.key, file.duration_ms, format, bitrate, sample_rate,
                        bit_depth, verify_state = 'verified', album.title, allow_copies
                 FROM song JOIN track ON coalesce(song_id, track.id) = song.key
                 JOIN file ON file.track_id = track.id JOIN album ON album.id = album_id
                 WHERE missing_since IS NULL AND read_error IS NULL
                 ORDER BY song.key, file.path"
            ))?
            .query_map([from], |row| {
                let quality = Quality {
                    format: row.get(7)?,
                    bitrate: row.get(8)?,
                    sample_rate: row.get(9)?,
                    bit_depth: row.get(10)?,
                };
                let file = known(row)?;
                Ok(Copy {
                    song: row.get(5)?,
                    length: row.get(6)?,
                    order: preferences.order(&quality),
                    is_verified: row.get(11)?,
                    is_home: home_of(c, file.track)? == file.track,
                    album: row.get(12)?,
                    allow_copies: row.get(13)?,
                    label: quality.label(),
                    file,
                })
            })?
            .collect()
        })?;
        let Some(last) = copies.last() else {
            return Ok(());
        };
        after = last.song;
        let mut changes = Vec::new();
        for group in copies.chunk_by(|a, b| a.song == b.song) {
            changes.extend(surplus(group));
        }
        store(db, plan, changes)?;
    }
}

/// Every copy but the best one. Equal tags are not enough: the lengths must
/// agree too.
fn surplus(copies: &[Copy]) -> Vec<Change> {
    let best = copies.iter().min_by(|a, b| {
        let key = |copy: &Copy| {
            (
                copy.order,
                !copy.is_home,
                !copy.is_verified,
                -copy.file.size,
            )
        };
        key(a).cmp(&key(b))
    });
    let Some(best) = best else { return Vec::new() };
    let mut changes = Vec::new();
    for copy in copies.iter().filter(|copy| copy.file.id != best.file.id) {
        let lengths = copy.length.zip(best.length);
        if lengths.is_none_or(|(a, b)| (a - b).abs() > SAME_LENGTH_MS) {
            continue;
        }
        let is_same_track = copy.file.track == best.file.track;
        // The user wants that release complete.
        if !is_same_track && (copy.allow_copies || best.allow_copies) {
            continue;
        }
        let place = if is_same_track {
            String::new()
        } else {
            format!(" on “{}”", best.album)
        };
        changes.push(Change {
            note: Some(format!(
                "This is {}. The {}{place} stays",
                copy.label, best.label
            )),
            keeps: Some(best.file.path.clone()),
            // Without it, another album would have a gap.
            is_chosen: is_same_track,
            ..Change::new(copy.file.clone())
        });
    }
    changes
}

/// Albums that downloads should complete, whose songs are not known yet, and
/// that have files in another edition.
pub fn unread_targets(c: &Connection) -> rusqlite::Result<Vec<i64>> {
    c.prepare(
        "SELECT DISTINCT target.id FROM album JOIN album AS target
             ON target.family_id = album.family_id AND target.is_target = 1
         WHERE album.is_target = 0 AND album.allow_copies = 0 AND target.source IS NOT NULL
             AND target.songs_checked_at IS NULL
             AND EXISTS (SELECT 1 FROM track JOIN file ON track_id = track.id
                         WHERE album_id = album.id)",
    )?
    .query_map([], |row| row.get(0))?
    .collect()
}

/// A file to move to the edition that is completed: the track that it becomes,
/// its album's title now, and what its tags will say.
type Gathered = (Known, i64, String, Sheet);

fn plan_merges(db: &Db, folders: &Folders, plan: i64) -> Result<(), DbError> {
    let template = db.read_blocking(Preferences::load)?.template;
    let found: Vec<Gathered> = db.read_blocking(|c| {
        let preferences = Preferences::load(c)?;
        // Songs of a single belong to the album that has them. A compilation
        // stays whole.
        let files: Vec<(Known, Quality, String)> = c
            .prepare(&format!(
                "SELECT {KNOWN}, format, bitrate, sample_rate, bit_depth, album.title
                 FROM file JOIN track ON track.id = track_id JOIN album ON album.id = album_id
                 WHERE missing_since IS NULL AND read_error IS NULL AND allow_copies = 0
                     AND song_id IS NOT NULL AND kind != 'compilation'
                 ORDER BY file.path"
            ))?
            .query_map([], |row| {
                let quality = Quality {
                    format: row.get(5)?,
                    bitrate: row.get(6)?,
                    sample_rate: row.get(7)?,
                    bit_depth: row.get(8)?,
                };
                Ok((known(row)?, quality, row.get(9)?))
            })?
            .collect::<rusqlite::Result<_>>()?;
        // The best file for each song that has none at its home.
        let mut best: BTreeMap<i64, ((usize, i64), Gathered)> = BTreeMap::new();
        for (file, quality, album) in files {
            let home = home_of(c, file.track)?;
            if home == file.track || !belongs(c, file.track, home)? || has_file(c, home)? {
                continue;
            }
            let order = preferences.order(&quality);
            if best.get(&home).is_some_and(|(other, _)| *other <= order) {
                continue;
            }
            let Some(sheet) = Sheet::of_track(c, home)? else {
                continue;
            };
            best.insert(home, (order, (file, home, album, sheet)));
        }
        Ok(best.into_values().map(|(_, found)| found).collect())
    })?;
    let mut changes = Vec::with_capacity(found.len());
    for (file, home, album, sheet) in found {
        // Into the folder that the edition has, with the tags of the files there.
        let entry = folder::enter(db, &folders.music, home, &sheet, &template, false)?;
        // Merge adds no number to a folder. It is left unticked instead.
        let stem = if entry.is_numbered {
            entry.sheet.path(&template)
        } else {
            entry.stem
        };
        changes.push(Change {
            to: Some(format!("{stem}.{}", ending(&file.path))),
            track: Some(home),
            tags: vec![("Album".into(), album, entry.sheet.album)],
            blocked: u8::from(entry.is_numbered),
            is_chosen: !entry.is_numbered,
            note: entry.is_numbered.then(|| FOLDER_TAKEN.into()),
            ..Change::new(file)
        });
    }
    store(db, plan, changes)
}

/// Whether a song may move there: to another edition of its album, or from a
/// single to an album.
fn belongs(c: &Connection, track: i64, home: i64) -> rusqlite::Result<bool> {
    c.prepare_cached(
        "SELECT this.family_id IS there.family_id OR (this.kind = 'single' AND there.kind != 'single')
         FROM track AS a JOIN album AS this ON this.id = a.album_id,
              track AS b JOIN album AS there ON there.id = b.album_id
         WHERE a.id = ?1 AND b.id = ?2",
    )?
    .query_row([track, home], |row| row.get(0))
}

fn has_file(c: &Connection, track: i64) -> rusqlite::Result<bool> {
    c.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM file WHERE track_id = ?1 AND missing_since IS NULL)",
    )?
    .query_row([track], |row| row.get(0))
}

struct Step {
    id: i64,
    file: Known,
    to: Option<String>,
    new_track: Option<i64>,
    tags: Vec<TagChange>,
    keeps: Option<String>,
    /// For a picture: the folder that it leaves.
    picture_from: Option<String>,
}

const STEP: &str = "SELECT id, file_id, path, size, mtime_ns, coalesce(old_track, 0), to_path,
                           new_track, tags, keeps, iif(kind = 'picture', folder_from, NULL)
                    FROM plan_change";

fn step(row: &rusqlite::Row<'_>) -> rusqlite::Result<Step> {
    let tags: Option<String> = row.get(8)?;
    Ok(Step {
        id: row.get(0)?,
        file: Known {
            id: row.get(1)?,
            path: row.get(2)?,
            size: row.get(3)?,
            mtime_ns: row.get(4)?,
            track: row.get(5)?,
        },
        to: row.get(6)?,
        new_track: row.get(7)?,
        tags: tags
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default(),
        keeps: row.get(9)?,
        picture_from: row.get(10)?,
    })
}

enum Problem {
    /// The change cannot be made. The others can.
    Skip(String),
    /// Another file has the name, and may be about to move away.
    Taken,
    Database(DbError),
}

impl From<DbError> for Problem {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

impl From<MoveError> for Problem {
    fn from(error: MoveError) -> Self {
        match error {
            MoveError::Database(error) => Self::Database(error),
            MoveError::Taken(_) => Self::Taken,
            error => Self::Skip(error.to_string()),
        }
    }
}

/// Marks a plan as being applied. False if it is not ready.
pub fn start_applying(tx: &Transaction<'_>, plan: i64) -> rusqlite::Result<bool> {
    let changed = tx.execute(
        "UPDATE plan SET state = 'applying' WHERE id = ?1 AND state = 'ready'",
        [plan],
    )?;
    Ok(changed > 0)
}

/// Makes the chosen changes of a plan. Call it from a blocking thread.
pub fn apply(db: &Db, folders: &Folders, plan: i64) -> Result<(), DbError> {
    let task: Option<String> = db.read_blocking(move |c| {
        let sql = "SELECT task FROM plan WHERE id = ?1";
        c.query_row(sql, [plan], |row| row.get(0)).optional()
    })?;
    let Some(task) = task.as_deref().and_then(Task::parse) else {
        return Ok(());
    };
    // An album may have come to a folder since the list was made.
    let mut moving_in = match task {
        Task::Rename | Task::Merge => Some(db.read_blocking(|c| {
            let template = Preferences::load(c)?.template;
            Ok((Holders::load(c, &template)?, template))
        })?),
        _ => None,
    };
    // Again as long as names get free, since files can take each other's.
    let mut names_are_final = false;
    loop {
        let mut after = 0;
        let (mut done, mut waiting) = (0, 0);
        loop {
            let from = after;
            let steps: Vec<Step> = db.read_blocking(move |c| {
                c.prepare_cached(&format!(
                    "{STEP} WHERE plan_id = ?1 AND id > ?2 AND is_chosen = 1
                         AND state = 'planned' ORDER BY id LIMIT {BATCH}"
                ))?
                .query_map([plan, from], step)?
                .collect()
            })?;
            let Some(last) = steps.last() else { break };
            after = last.id;
            for step in steps {
                let is_held = match &mut moving_in {
                    Some((holders, template)) => !may_enter(db, holders, template, &step)?,
                    None => false,
                };
                let result = match task {
                    _ if is_held => Err(Problem::Skip(FOLDER_TAKEN.into())),
                    Task::Rename => match &step.picture_from {
                        Some(from) => put_picture(db, folders, plan, &step, from, names_are_final),
                        None => put(db, folders, plan, &step, None),
                    },
                    Task::Merge => merge(db, folders, plan, &step),
                    Task::Retag => retag(db, folders, &step),
                    Task::Duplicates => remove(db, folders, plan, &step),
                    Task::Lyrics => want_lyrics(db, folders, &step),
                };
                let (state, error) = match result {
                    Ok(()) => ("done", None),
                    Err(Problem::Taken) if !names_are_final => {
                        waiting += 1;
                        continue;
                    }
                    Err(Problem::Taken) => ("skipped", Some("Another file has this name".into())),
                    Err(Problem::Skip(reason)) => ("skipped", Some(reason)),
                    Err(Problem::Database(error)) => return Err(error),
                };
                done += 1;
                db.write_blocking(move |tx| {
                    tx.execute(
                        "UPDATE plan_change SET state = ?2, error = ?3 WHERE id = ?1",
                        params![step.id, state, error],
                    )
                })?;
            }
        }
        if waiting == 0 || names_are_final {
            break;
        }
        names_are_final = done == 0;
    }
    match task {
        Task::Rename => db.write_blocking(move |tx| move_folders(tx, plan))?,
        Task::Retag => reread_folders(db, folders, plan)?,
        _ => {}
    }
    db.write_blocking(move |tx| {
        tx.execute(
            "UPDATE plan SET state = 'done', applied_at = ?2 WHERE id = ?1",
            params![plan, unix_now()],
        )
    })?;
    Ok(())
}

/// Whether no other album has the folder that the step moves a song into.
fn may_enter(db: &Db, holders: &mut Holders, template: &str, step: &Step) -> Result<bool, DbError> {
    let Some(to) = step.to.as_deref() else {
        return Ok(true);
    };
    let new = folder::folder_of(to, template);
    let Some(new) = new.filter(|_| step.picture_from.is_none()) else {
        return Ok(true);
    };
    if folder::folder_of(&step.file.path, template) == Some(new) {
        return Ok(true);
    }
    let track = step.new_track.unwrap_or(step.file.track);
    let found = db.read_blocking(move |c| {
        let album: Option<i64> = c
            .query_row("SELECT album_id FROM track WHERE id = ?1", [track], |row| {
                row.get(0)
            })
            .optional()?;
        match album {
            Some(album) => Ok(Some((folder::family(c, album)?, folder::stored(c, album)?))),
            None => Ok(None),
        }
    })?;
    Ok(found.is_none_or(|(family, stored)| {
        stored.is_some_and(|stored| stored.path == new) || holders.claim(new, family)
    }))
}

/// A stored folder that a plan changes the place of, and where its songs are
/// now.
struct FolderMove {
    id: i64,
    from: String,
    to: String,
    /// Songs where they were, and where they were to go.
    back: u32,
    moved: u32,
    songs: u32,
}

fn folder_moves(c: &Connection, plan: i64) -> rusqlite::Result<Vec<FolderMove>> {
    c.prepare(
        "SELECT folder_id, folder_from, folder_to,
                sum(file.path IS plan_change.path), sum(file.path IS to_path), count(*)
         FROM plan_change LEFT JOIN file ON file.id = file_id
         WHERE plan_id = ?1 AND kind = 'song' AND folder_id IS NOT NULL
             AND folder_from != folder_to
         GROUP BY folder_id, folder_from, folder_to",
    )?
    .query_map([plan], |row| {
        Ok(FolderMove {
            id: row.get(0)?,
            from: row.get(1)?,
            to: row.get(2)?,
            back: row.get(3)?,
            moved: row.get(4)?,
            songs: row.get(5)?,
        })
    })?
    .collect()
}

/// A stored folder goes where most of its songs went.
fn move_folders(tx: &Transaction<'_>, plan: i64) -> rusqlite::Result<()> {
    for FolderMove {
        id,
        from,
        to,
        moved,
        songs,
        ..
    } in folder_moves(tx, plan)?
    {
        if 2 * moved <= songs {
            continue;
        }
        // The template has no folder for an album any more.
        if to.is_empty() {
            tx.execute(
                "UPDATE album SET folder_id = NULL WHERE folder_id = ?1",
                [id],
            )?;
        } else {
            store_path(tx, id, &from, &to)?;
        }
    }
    Ok(())
}

fn store_path(tx: &Transaction<'_>, id: i64, from: &str, to: &str) -> rusqlite::Result<()> {
    // One that no album has is in the way for nothing.
    tx.execute(
        "DELETE FROM album_folder WHERE path = ?1 AND id != ?2
             AND NOT EXISTS (SELECT 1 FROM album WHERE folder_id = album_folder.id)",
        params![to, id],
    )?;
    tx.execute(
        "UPDATE OR IGNORE album_folder SET path = ?3 WHERE id = ?1 AND path = ?2",
        params![id, from, to],
    )?;
    Ok(())
}

/// Back to where it was, if that is where most of its songs are again.
fn move_folders_back(db: &Db, plan: i64) -> Result<(), DbError> {
    db.write_blocking(move |tx| {
        for FolderMove {
            id,
            from,
            to,
            back,
            moved,
            ..
        } in folder_moves(tx, plan)?
        {
            if back == 0 || back < moved {
                continue;
            }
            if !to.is_empty() {
                store_path(tx, id, &to, &from)?;
                continue;
            }
            let albums: Vec<i64> = tx
                .prepare(
                    "SELECT DISTINCT album_id FROM plan_change
                         JOIN file ON file.id = file_id JOIN track ON track.id = track_id
                     WHERE plan_id = ?1 AND folder_id = ?2",
                )?
                .query_map([plan, id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            albums
                .into_iter()
                .try_for_each(|album| folder::restore(tx, album, &from))?;
        }
        Ok(())
    })?;
    Ok(())
}

/// The folders whose album tags the user accepted take them over.
fn reread_folders(db: &Db, folders: &Folders, plan: i64) -> Result<(), DbError> {
    let changed: Vec<i64> = db.read_blocking(move |c| {
        c.prepare(
            r#"SELECT DISTINCT folder_id FROM plan_change
               WHERE plan_id = ?1 AND state = 'done' AND folder_id IS NOT NULL
                   AND (tags LIKE '%["Album",%' OR tags LIKE '%["Album artist",%'
                        OR tags LIKE '%["Year",%')"#,
        )?
        .query_map([plan], |row| row.get(0))?
        .collect()
    })?;
    changed
        .into_iter()
        .try_for_each(|id| folder::reread(db, &folders.music, id))
}

/// Moves a picture after its songs, if none is left behind.
fn put_picture(
    db: &Db,
    folders: &Folders,
    plan: i64,
    step: &Step,
    from: &str,
    names_are_final: bool,
) -> Result<(), Problem> {
    if holds(&folders.music, from).songs > 0 {
        // The songs may still be waiting for their names.
        return Err(if names_are_final {
            Problem::Skip("Songs stayed in its folder".into())
        } else {
            Problem::Taken
        });
    }
    let details = fs::metadata(folders.music.join(&step.file.path)).ok();
    if details.map(|details| stamp(&details)) != Some((step.file.size, step.file.mtime_ns)) {
        return Err(Problem::Skip("The file changed since the preview".into()));
    }
    let to = step.to.as_deref().unwrap_or(&step.file.path);
    let mut change = Move::new(
        Kind::Rename,
        Spot::music(&step.file.path)?,
        Spot::music(to)?,
    );
    change.batch = Some(plan);
    Ok(moves::carry_out(db, folders, &change)?)
}

/// Refuses a file that is not as the preview showed it.
fn as_planned(db: &Db, folders: &Folders, file: &Known) -> Result<(), Problem> {
    let (id, path) = (file.id, file.path.clone());
    let is_known: bool = db.read_blocking(move |c| {
        let sql = "SELECT EXISTS (SELECT 1 FROM file WHERE id = ?1 AND path = ?2)";
        c.query_row(sql, params![id, path], |row| row.get(0))
    })?;
    if !is_known {
        return Err(Problem::Skip("The file moved since the preview".into()));
    }
    unchanged(folders, file).map(|_| ()).map_err(Problem::Skip)
}

/// Moves a file to its new name.
fn put(
    db: &Db,
    folders: &Folders,
    plan: i64,
    step: &Step,
    track: Option<i64>,
) -> Result<(), Problem> {
    as_planned(db, folders, &step.file)?;
    let to = step.to.as_deref().unwrap_or(&step.file.path);
    // A file can change its edition and keep its name.
    if to == step.file.path && track.is_none() {
        return Ok(());
    }
    let mut change = Move::new(
        Kind::Rename,
        Spot::music(&step.file.path)?,
        Spot::music(to)?,
    );
    change.file = Some(step.file.id);
    change.track = track;
    change.batch = Some(plan);
    Ok(moves::carry_out(db, folders, &change)?)
}

fn merge(db: &Db, folders: &Folders, plan: i64, step: &Step) -> Result<(), Problem> {
    let Some(home) = step.new_track else {
        return Err(Problem::Skip("It has no new place".into()));
    };
    let (is_taken, sheet) =
        db.read_blocking(move |c| Ok((has_file(c, home)?, Sheet::of_track(c, home)?)))?;
    let Some(sheet) = sheet.filter(|_| !is_taken) else {
        let reason = "The album changed since the preview";
        return Err(Problem::Skip(reason.into()));
    };
    let template = db.read_blocking(Preferences::load)?.template;
    // Read what both folders say before the file changes either.
    let old = step.file.track;
    if let Some(found) = db.read_blocking(move |c| stored_of(c, old))? {
        folder::values(db, &folders.music, &found)?;
    }
    let sheet = folder::enter(db, &folders.music, home, &sheet, &template, false)?.sheet;
    put(db, folders, plan, step, Some(home))?;
    let to = step.to.clone().unwrap_or_else(|| step.file.path.clone());
    let path = Spot::music(&to)?;
    let written = write_tags(&folders.full(&path), &sheet, None);
    note_new_tags(db, folders, step.file.id, &to)?;
    db.write_blocking(move |tx| folder::arrived(tx, home))?;
    written
        .map_err(|error| Problem::Skip(format!("It moved, but its tags did not change: {error}")))
}

/// The folder that is stored for the album of the track.
fn stored_of(c: &Connection, track: i64) -> rusqlite::Result<Option<folder::Found>> {
    let album: Option<i64> = c
        .query_row("SELECT album_id FROM track WHERE id = ?1", [track], |row| {
            row.get(0)
        })
        .optional()?;
    match album {
        Some(album) => folder::stored(c, album),
        None => Ok(None),
    }
}

fn retag(db: &Db, folders: &Folders, step: &Step) -> Result<(), Problem> {
    as_planned(db, folders, &step.file)?;
    let (track, path) = (step.file.track, step.file.path.clone());
    let found = db.read_blocking(move |c| {
        let template = Preferences::load(c)?.template;
        expected(c, &path, track, &template)
    })?;
    let Expected::Tags(sheet, _) = found else {
        return Err(Problem::Skip("It is left as it is".into()));
    };
    let now = tag_changes(folders, &step.file, &sheet).map_err(Problem::Skip)?;
    if now != step.tags {
        let reason = "The album changed since the preview";
        return Err(Problem::Skip(reason.into()));
    }
    let path = folders.full(&Spot::music(&step.file.path)?);
    correct_tags(&path, &step.tags).map_err(Problem::Skip)?;
    note_new_tags(db, folders, step.file.id, &step.file.path)
}

/// Saves what writing tags changed about the file, so that the next scan does
/// not read it as a new one.
fn note_new_tags(db: &Db, folders: &Folders, file: i64, path: &str) -> Result<(), Problem> {
    let path = LibraryPath::new(path).map_err(MoveError::from)?;
    let read = look_at(&folders.music, path).map_err(|e| Problem::Skip(e.to_string()))?;
    db.write_blocking(move |tx| {
        note_change(tx, &read.path, unix_now())?;
        tx.execute(
            "UPDATE file SET size = ?2, mtime_ns = ?3 WHERE id = ?1",
            params![file, read.size, read.mtime_ns],
        )
    })?;
    Ok(())
}

/// Puts the song on the list of the job that asks the services.
fn want_lyrics(db: &Db, folders: &Folders, step: &Step) -> Result<(), Problem> {
    let full = folders.full(&Spot::music(&step.file.path)?);
    if !full.is_file() {
        return Err(Problem::Skip("The file is gone".into()));
    }
    if !lyrics::beside(&full).is_empty() {
        return Err(Problem::Skip("It has lyrics by now".into()));
    }
    let track = step.file.track;
    db.write_blocking(move |tx| lyrics::want(tx, track))?;
    Ok(())
}

fn remove(db: &Db, folders: &Folders, plan: i64, step: &Step) -> Result<(), Problem> {
    as_planned(db, folders, &step.file)?;
    // The copy that stays must still be there.
    let kept = match &step.keeps {
        Some(path) => Some(LibraryPath::new(path).map_err(MoveError::from)?),
        None => None,
    };
    let kept = kept.filter(|path| folders.music.join(path.as_str()).is_file());
    if kept.is_none() {
        return Err(Problem::Skip("The copy to keep is gone".into()));
    }
    let reason = "A surplus copy";
    let (file, batch) = (step.file.id, Some(plan));
    Ok(recycle(db, folders, file, reason, batch, kept.as_ref())?)
}

/// Takes back the moves of a plan, the last one first. Corrected tags stay.
/// Returns how many files could not go back.
pub fn undo(db: &Db, folders: &Folders, plan: i64) -> Result<usize, DbError> {
    let moved: Vec<i64> = db.read_blocking(move |c| {
        c.prepare("SELECT id FROM file_op WHERE batch = ?1 AND state = 'done' ORDER BY id DESC")?
            .query_map([plan], |row| row.get(0))?
            .collect()
    })?;
    let mut waiting = moved;
    let mut failed = 0;
    // Again as long as names get free.
    loop {
        let before = waiting.len();
        let mut taken = Vec::new();
        for op in waiting {
            match take_back(db, folders, op) {
                Ok(()) => db.write_blocking(move |tx| {
                    tx.execute("UPDATE file_op SET state = 'undone' WHERE id = ?1", [op])
                })?,
                Err(Problem::Taken) => {
                    taken.push(op);
                    0
                }
                Err(Problem::Skip(error)) => {
                    tracing::warn!(op, error, "a file could not go back");
                    failed += 1;
                    0
                }
                Err(Problem::Database(error)) => return Err(error),
            };
        }
        if taken.is_empty() || taken.len() == before {
            failed += taken.len();
            break;
        }
        waiting = taken;
    }
    move_folders_back(db, plan)?;
    // A run with files that could not go back stays, so that it can be tried again.
    db.write_blocking(move |tx| {
        tx.execute(
            "UPDATE plan SET state = 'undone' WHERE id = ?1 AND NOT EXISTS
                 (SELECT 1 FROM file_op WHERE batch = ?1 AND state = 'done')",
            [plan],
        )
    })?;
    Ok(failed)
}

fn take_back(db: &Db, folders: &Folders, op: i64) -> Result<(), Problem> {
    let (kind, from, to, file, old_track, recycled) = db.read_blocking(move |c| {
        c.query_row(
            "SELECT kind, from_path, to_path, file_id,
                    (SELECT old_track FROM plan_change JOIN track ON track.id = old_track
                     WHERE plan_id = batch AND plan_change.file_id = file_op.file_id
                         AND new_track IS NOT NULL),
                    (SELECT id FROM recycled WHERE 'work/' || path = to_path)
             FROM file_op WHERE id = ?1",
            [op],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<i64>>(3)?,
                    row.get::<_, Option<i64>>(4)?,
                    row.get::<_, Option<i64>>(5)?,
                ))
            },
        )
    })?;
    if kind == "recycle" {
        let Some(recycled) = recycled else {
            return Err(Problem::Skip("It is no longer in the recycle bin".into()));
        };
        return Ok(moves::restore(db, folders, recycled)?);
    }
    let (from, to) = (Spot::parse(&from)?, Spot::parse(&to)?);
    let now_at = to.path().to_string();
    let is_there: bool = match file {
        Some(_) => db.read_blocking(move |c| {
            let sql = "SELECT EXISTS (SELECT 1 FROM file WHERE id = ?1 AND path = ?2)";
            c.query_row(sql, params![file, now_at], |row| row.get(0))
        })?,
        // A picture.
        None => folders.full(&to).is_file(),
    };
    if !is_there {
        return Err(Problem::Skip("It moved since then".into()));
    }
    let path = from.path().to_string();
    let mut change = Move::new(Kind::Rename, to, from);
    change.file = file;
    change.track = old_track;
    moves::carry_out(db, folders, &change)?;
    if let (Some(track), Some(file)) = (old_track, file)
        && let (Some(sheet), stored) =
            db.read_blocking(move |c| Ok((Sheet::of_track(c, track)?, stored_of(c, track)?)))?
    {
        // Back in its folder, it says what its neighbours say.
        let values = stored
            .filter(|found| path.starts_with(&folder::range(&found.path).0))
            .and_then(|found| found.values);
        let sheet = values.map_or_else(|| sheet.clone(), |values| sheet.in_folder(&values));
        let full = folders.full(&Spot::music(&path)?);
        let written = write_tags(&full, &sheet, None);
        note_new_tags(db, folders, file, &path)?;
        if let Err(error) = written {
            // The file is back, so there is nothing to try again.
            db.write_blocking(move |tx| {
                tx.execute("UPDATE file_op SET state = 'undone' WHERE id = ?1", [op])
            })?;
            return Err(Problem::Skip(error));
        }
    }
    Ok(())
}

/// After a restart: a half-made plan is worth nothing, and one that was being
/// applied can go on.
pub fn recover(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    // Folders follow the songs that had moved when it stopped.
    let applying: Vec<i64> = tx
        .prepare("SELECT id FROM plan WHERE state = 'applying' AND task = 'rename'")?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    applying
        .into_iter()
        .try_for_each(|plan| move_folders(tx, plan))?;
    tx.execute_batch(
        "DELETE FROM plan WHERE state = 'making';
         UPDATE plan SET state = 'ready' WHERE state = 'applying';",
    )
}

/// Forgets plans that were made or used before this time.
pub fn forget_older(tx: &Transaction<'_>, before: i64) -> rusqlite::Result<()> {
    let sql = "UPDATE file_op SET batch = NULL WHERE batch IN
                   (SELECT id FROM plan WHERE coalesce(applied_at, created_at) < ?1)";
    tx.execute(sql, [before])?;
    let sql = "DELETE FROM plan WHERE coalesce(applied_at, created_at) < ?1";
    tx.execute(sql, [before])?;
    Ok(())
}
