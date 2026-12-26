//! The library tasks: rename files, correct tags, recycle surplus copies, move
//! songs to the edition that is being completed, and find missing lyrics.
//!
//! Each task first writes down every change that it would make. Applying the
//! plan does exactly those that are chosen, and leaves alone every file that
//! changed since.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

use super::home::home_of;
use super::lyrics;
use super::moves::{self, Folders, Kind, Move, MoveError, Spot, note_change, recycle};
use super::scan::{look_at, unix_now};
use super::sheet::{Sheet, correct_tags, write_tags};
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
        }
    }

    fn store(&self, tx: &Transaction<'_>, plan: i64) -> rusqlite::Result<()> {
        let tags = (!self.tags.is_empty()).then(|| serde_json::json!(self.tags).to_string());
        tx.prepare_cached(
            "INSERT INTO plan_change (plan_id, file_id, path, size, mtime_ns, to_path, old_track,
                                      new_track, tags, keeps, note, is_chosen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )?
        .execute(params![
            plan,
            self.file.id,
            self.file.path,
            self.file.size,
            self.file.mtime_ns,
            self.to,
            self.file.track,
            self.track,
            tags,
            self.keeps,
            self.note,
            self.is_chosen,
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
    match task {
        Task::Rename => plan_names(db, plan)?,
        Task::Retag => plan_tags(db, folders, plan)?,
        Task::Duplicates => plan_duplicates(db, plan)?,
        Task::Merge => plan_merges(db, plan)?,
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
        path.to_lowercase().hash(&mut hasher);
        hasher.finish()
    }

    fn take(&mut self, path: &str) -> bool {
        self.0.insert(Self::hash(path))
    }

    /// The name itself, or with a number if another file has it.
    fn free(&mut self, stem: &str, ending: &str) -> String {
        let mut path = format!("{stem}.{ending}");
        let mut count = 2;
        while !self.take(&path) {
            path = format!("{stem} ({count}).{ending}");
            count += 1;
        }
        path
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

fn plan_names(db: &Db, plan: i64) -> Result<(), DbError> {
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
    for path in &unnamed {
        names.take(path);
    }
    drop(unnamed);
    for is_first in [true, false] {
        let mut after = String::new();
        loop {
            let (template, from) = (template.clone(), after);
            let files: Vec<(Known, String)> = db.read_blocking(move |c| {
                let files = files_after(c, &from)?.into_iter().map(|file| {
                    let sheet = Sheet::of_track(c, file.track)?.unwrap_or_default();
                    Ok((file, sheet.path(&template)))
                });
                files.collect()
            })?;
            let Some((last, _)) = files.last() else { break };
            after = last.path.clone();
            let mut changes = Vec::new();
            for (file, stem) in files {
                if is_named(&file.path, &stem) {
                    if is_first {
                        names.take(&file.path);
                    }
                } else if !is_first {
                    let to = names.free(&stem, ending(&file.path));
                    changes.push(Change {
                        to: Some(to),
                        ..Change::new(file)
                    });
                }
            }
            store(db, plan, changes)?;
        }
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

/// Only albums that a provider lists. For the others, the tags are all that
/// is known.
fn plan_tags(db: &Db, folders: &Folders, plan: i64) -> Result<(), DbError> {
    let mut after = String::new();
    loop {
        let from = after;
        let (last, files) = db.read_blocking(move |c| {
            let files = files_after(c, &from)?;
            let last = files.last().map(|file| file.path.clone());
            let mut listed = Vec::new();
            for file in files {
                if is_listed(c, file.track)?
                    && let Some(sheet) = Sheet::of_track(c, file.track)?
                {
                    listed.push((file, sheet));
                }
            }
            Ok((last, listed))
        })?;
        let Some(last) = last else { return Ok(()) };
        after = last;
        let changes = files.into_iter().filter_map(|(file, sheet)| {
            let tags = tag_changes(folders, &file, &sheet).ok()?;
            (!tags.is_empty()).then(|| Change {
                tags,
                ..Change::new(file)
            })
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

fn plan_merges(db: &Db, plan: i64) -> Result<(), DbError> {
    let found: Vec<Change> = db.read_blocking(|c| {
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
        let mut best: std::collections::BTreeMap<i64, ((usize, i64), Change)> =
            std::collections::BTreeMap::new();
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
            let to = format!(
                "{}.{}",
                sheet.path(&preferences.template),
                ending(&file.path)
            );
            let change = Change {
                to: Some(to),
                track: Some(home),
                tags: vec![("Album".into(), album, sheet.album)],
                ..Change::new(file)
            };
            best.insert(home, (order, change));
        }
        Ok(best.into_values().map(|(_, change)| change).collect())
    })?;
    store(db, plan, found)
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
}

const STEP: &str = "SELECT id, file_id, path, size, mtime_ns, old_track, to_path, new_track, tags,
                           keeps FROM plan_change";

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
                let result = match task {
                    Task::Rename => put(db, folders, plan, &step, None),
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
    db.write_blocking(move |tx| {
        tx.execute(
            "UPDATE plan SET state = 'done', applied_at = ?2 WHERE id = ?1",
            params![plan, unix_now()],
        )
    })?;
    Ok(())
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
    put(db, folders, plan, step, Some(home))?;
    let to = step.to.clone().unwrap_or_else(|| step.file.path.clone());
    let path = Spot::music(&to)?;
    let written = write_tags(&folders.full(&path), &sheet, None);
    note_new_tags(db, folders, step.file.id, &to)?;
    written
        .map_err(|error| Problem::Skip(format!("It moved, but its tags did not change: {error}")))
}

fn retag(db: &Db, folders: &Folders, step: &Step) -> Result<(), Problem> {
    as_planned(db, folders, &step.file)?;
    let track = step.file.track;
    let sheet = db.read_blocking(move |c| Sheet::of_track(c, track))?;
    let sheet = sheet.unwrap_or_default();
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
    let is_there: bool = db.read_blocking(move |c| {
        let sql = "SELECT EXISTS (SELECT 1 FROM file WHERE id = ?1 AND path = ?2)";
        c.query_row(sql, params![file, now_at], |row| row.get(0))
    })?;
    if !is_there {
        return Err(Problem::Skip("It moved since then".into()));
    }
    let path = from.path().to_string();
    let mut change = Move::new(Kind::Rename, to, from);
    change.file = file;
    change.track = old_track;
    moves::carry_out(db, folders, &change)?;
    if let (Some(track), Some(file)) = (old_track, file)
        && let Some(sheet) = db.read_blocking(move |c| Sheet::of_track(c, track))?
    {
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
