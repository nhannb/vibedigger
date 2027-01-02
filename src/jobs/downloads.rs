//! Getting one song: search, transfer, check, import.
//!
//! Every step is saved in the `download` table before the next one starts. A
//! worker reads the row, does the step that its state names, and goes on until
//! the row is done, so after a restart it simply goes on.
//!
//! A file from the import folder is a row too. It starts at the check.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use tokio::sync::{Mutex as AsyncMutex, Notify, Semaphore};
use tokio::task::JoinSet;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep};

use super::notices::NoticeJob;
use super::torrents::{Attached, NOT_SET_UP, NotPicked, Picked, TorrentJob, TorrentPatience};
use crate::contracts::{FileSharing, LibraryPath, Outcome, ProviderError, Transfer, TransferState};
use crate::db::{Db, DbError};
use crate::library::folder;
use crate::library::incoming::{self, Original};
use crate::library::moves::{self, Folders, Kind, Move, MoveError, Spot, free_place, holding};
use crate::library::scan::unix_now;
use crate::library::sheet::{Cover, Extras, Sheet, write_extras, write_own_tags, write_tags};
use crate::library::{catalogue, home, lyrics, measure, tags};
use crate::preferences::{Preferences, Verification};
use crate::providers::Providers;
use crate::rules::quality::{Quality, is_lossless};
use crate::rules::retry::{self, Attempt};
use crate::rules::search::{Judged, Wish, queries, rank, wrong_length};
use crate::rules::torrents::JudgedTorrent;
use crate::rules::verify::{Verdict, Wanted, judge};
use crate::rules::{lossless, text};

/// Downloads that run at once.
const WORKERS: usize = 3;
/// Files from the import folder that are worked on at once. They need no
/// network, so they do not wait for the downloads.
const IMPORTERS: usize = 2;
const LOOK_AT_WANTED: Duration = Duration::from_secs(30 * 60);
/// Songs taken from the list of wanted ones each time.
const WANTED_AT_ONCE: usize = 60;
const UPGRADES_AT_ONCE: usize = 20;
/// Files tried for one song.
const TRIES: usize = 5;
/// Days until a song that nobody shares is searched for again.
const MISSING_WAIT: f64 = 1.0;
/// Days until a better file is searched for again.
const UPGRADE_WAIT: f64 = 7.0;
const BUSY: &str = "This song is being downloaded right now. Try again when it is done";
const HAVE_IT: &str = "You have this song already. Pick it on the Import page to replace the file";

/// The states in which a worker has something to do.
const WORKING: &str = "('queued', 'searching', 'transferring', 'checking', 'importing')";
const ENDED: &str = "('done', 'quarantined', 'failed', 'cancelled')";

/// How patient the job is. Tests are less so.
#[derive(Debug, Clone, Copy)]
pub struct Patience {
    /// Between two looks at a transfer.
    pub poll: Duration,
    /// In the other side's queue.
    pub queued: Duration,
    /// The same, for a file that the user picked.
    pub picked: Duration,
    /// Without a new byte.
    pub stalled: Duration,
    /// Until a service that does not answer is asked again.
    pub outage: Duration,
    pub torrents: TorrentPatience,
}

impl Default for Patience {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(2),
            queued: Duration::from_secs(15 * 60),
            picked: Duration::from_secs(12 * 60 * 60),
            stalled: Duration::from_secs(3 * 60),
            outage: Duration::from_secs(30),
            torrents: TorrentPatience::default(),
        }
    }
}

pub struct DownloadJob {
    db: Db,
    folders: Folders,
    providers: Providers,
    notices: Arc<NoticeJob>,
    patience: Patience,
    slots: Arc<Semaphore>,
    import_slots: Arc<Semaphore>,
    /// The downloads that have a worker.
    active: Mutex<HashSet<i64>>,
    /// Decoding takes memory and the whole processor, so one at a time.
    checking: AsyncMutex<()>,
    wake: Arc<Notify>,
    torrents: Arc<TorrentJob>,
}

/// Why the user cannot have this.
#[derive(Debug, thiserror::Error)]
pub enum Refused {
    #[error("{0}")]
    Because(String),
    #[error("not found")]
    NotFound,
    #[error(transparent)]
    Database(#[from] DbError),
    #[error(transparent)]
    Move(MoveError),
}

impl From<NotPicked> for Refused {
    fn from(error: NotPicked) -> Self {
        match error {
            NotPicked::NotFound => Self::NotFound,
            NotPicked::Because(text) => Self::Because(text),
            NotPicked::Database(error) => Self::Database(error),
        }
    }
}

impl From<MoveError> for Refused {
    fn from(error: MoveError) -> Self {
        match error {
            MoveError::Database(error) => Self::Database(error),
            error => Self::Move(error),
        }
    }
}

/// How a step ended, if it did not simply go on.
enum Stop {
    /// This file is of no use. Try the next one.
    Next {
        reason: String,
        same_user: bool,
    },
    /// No other file would do better.
    Give(String),
    /// The user cancelled, or the row is gone.
    Cancelled,
    Database(DbError),
}

impl From<DbError> for Stop {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

impl From<MoveError> for Stop {
    fn from(error: MoveError) -> Self {
        match error {
            MoveError::Database(error) => Self::Database(error),
            error => Self::Give(error.to_string()),
        }
    }
}

struct Row {
    id: i64,
    track: Option<i64>,
    reason: String,
    state: String,
    is_picked: bool,
    search: Option<String>,
    candidates: Vec<Judged>,
    place: usize,
    asked_at: Option<i64>,
    transfer: Option<String>,
    held: Option<String>,
    existing: Option<i64>,
    original: Option<Original>,
    uses_torrents: bool,
    error: Option<String>,
}

fn load(c: &Connection, id: i64) -> rusqlite::Result<Option<Row>> {
    c.prepare_cached(
        "SELECT id, track_id, reason, state, is_picked, search_id, candidates, place, asked_at,
                transfer_id, held_path, existing_file_id, import_path, import_size, import_mtime_ns,
                uses_torrents, error
         FROM download WHERE id = ?1",
    )?
    .query_row([id], |row| {
        let candidates: Option<String> = row.get(6)?;
        let original = match row.get(12)? {
            Some(path) => Some(Original {
                path,
                size: row.get(13)?,
                mtime_ns: row.get(14)?,
            }),
            None => None,
        };
        Ok(Row {
            original,
            uses_torrents: row.get(15)?,
            error: row.get(16)?,
            id: row.get(0)?,
            track: row.get(1)?,
            reason: row.get(2)?,
            state: row.get(3)?,
            is_picked: row.get(4)?,
            search: row.get(5)?,
            candidates: candidates
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default(),
            place: row.get(7)?,
            asked_at: row.get(8)?,
            transfer: row.get(9)?,
            held: row.get(10)?,
            existing: row.get(11)?,
        })
    })
    .optional()
}

impl Row {
    fn candidate(&self) -> Option<&Judged> {
        self.candidates.get(self.place)
    }
}

fn track_seconds(
    c: &Connection,
    track: i64,
    existing: Option<i64>,
) -> rusqlite::Result<Option<u32>> {
    let seconds = c.query_row(
        "SELECT coalesce(track.duration_ms, file.duration_ms) FROM track
                 LEFT JOIN file ON file.id = ?2 WHERE track.id = ?1",
        params![track, existing],
        |row| row.get::<_, Option<i64>>(0),
    )?;
    Ok(seconds.and_then(|ms| u32::try_from((ms + 500) / 1000).ok()))
}

/// What to look for. `existing` is the file that is to be replaced.
pub fn wish(
    c: &Connection,
    id: i64,
    track: i64,
    existing: Option<i64>,
) -> rusqlite::Result<Option<Wish>> {
    let preferences = Preferences::load(c)?;
    let Some(sheet) = Sheet::of_track(c, track)? else {
        return Ok(None);
    };
    let seconds = track_seconds(c, track, existing)?;
    let existing = best_file(c, track, &preferences)?.map(|(_, quality)| quality);
    Ok(Some(Wish {
        title: sheet.title,
        artist: sheet.artist,
        album: sheet.album,
        seconds,
        existing: existing.filter(|_| row_wants_better(c, id).unwrap_or(true)),
    }))
}

/// The best file of a track that is in place, with its quality.
pub fn best_file(
    c: &Connection,
    track: i64,
    preferences: &Preferences,
) -> rusqlite::Result<Option<(i64, Quality)>> {
    let files: Vec<(i64, Quality)> = c
        .prepare_cached(
            "SELECT id, format, bitrate, sample_rate, bit_depth FROM file
             WHERE track_id = ?1 AND missing_since IS NULL AND format IS NOT NULL ORDER BY id",
        )?
        .query_map([track], |row| {
            let quality = Quality {
                format: row.get(1)?,
                bitrate: row.get(2)?,
                sample_rate: row.get(3)?,
                bit_depth: row.get(4)?,
            };
            Ok((row.get(0)?, quality))
        })?
        .collect::<rusqlite::Result<_>>()?;
    let key = |quality: &Quality| (quality.rank(&preferences.targets), -quality.score());
    Ok(files.into_iter().min_by(|(_, a), (_, b)| {
        key(a)
            .partial_cmp(&key(b))
            .unwrap_or(std::cmp::Ordering::Equal)
    }))
}

/// Starts a download, unless the song has one that is running. Answers the
/// download's id, and whether it is new.
pub(super) fn insert(
    tx: &Transaction<'_>,
    track: i64,
    reason: &str,
    is_picked: bool,
    existing: Option<i64>,
) -> rusqlite::Result<Option<(i64, bool)>> {
    let running = tx
        .prepare_cached(&format!(
            "SELECT id FROM download WHERE track_id = ?1 AND state NOT IN {ENDED}"
        ))?
        .query_row([track], |row| row.get(0))
        .optional()?;
    if let Some(id) = running {
        // It need not wait for its turn when the user asks for it.
        tx.execute(
            "UPDATE download SET is_picked = 1, reason = ?2
             WHERE id = ?1 AND ?3 AND state = 'queued'",
            params![id, reason, is_picked],
        )?;
        return Ok(Some((id, false)));
    }
    let id = tx
        .prepare_cached(
            "INSERT INTO download (track_id, title, artist, reason, state, is_picked,
                                   existing_file_id, created_at, updated_at)
             SELECT id, title, artist_credit, ?2, 'queued', ?3, ?4, ?5, ?5
             FROM track WHERE id = ?1 RETURNING id",
        )?
        .query_row(
            params![track, reason, is_picked, existing, unix_now()],
            |row| row.get(0),
        )
        .optional()?;
    Ok(id.map(|id| (id, true)))
}

/// Lets the file go through the checks and into the library, in place of
/// `replaces` if the user agreed to that. Answers false if the song is being
/// downloaded right now. Call [`DownloadJob::wake`] afterwards.
pub fn insert_import(
    tx: &Transaction<'_>,
    track: i64,
    original: &Original,
    replaces: Option<i64>,
) -> rusqlite::Result<bool> {
    let Some((id, true)) = insert(tx, track, "manual", true, replaces)? else {
        return Ok(false);
    };
    tx.execute(
        "UPDATE download SET import_path = ?2, size = ?3, import_size = ?3, import_mtime_ns = ?4
         WHERE id = ?1",
        params![id, original.path, original.size, original.mtime_ns],
    )?;
    Ok(true)
}

/// A library file's path, its track, and whether it is gone.
fn library_file(c: &Connection, id: i64) -> rusqlite::Result<Option<(String, Option<i64>, bool)>> {
    let sql = "SELECT path, track_id, missing_since IS NOT NULL FROM file WHERE id = ?1";
    c.query_row(sql, [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .optional()
}

/// Whether the track has a file that is in place.
fn has_file(c: &Connection, track: i64) -> rusqlite::Result<bool> {
    let sql = "SELECT EXISTS (SELECT 1 FROM file WHERE track_id = ?1 AND missing_since IS NULL)";
    c.query_row(sql, [track], |row| row.get(0))
}

impl DownloadJob {
    pub fn new(
        db: Db,
        folders: Folders,
        providers: Providers,
        notices: Arc<NoticeJob>,
        patience: Patience,
    ) -> Arc<Self> {
        let wake = Arc::new(Notify::new());
        let torrents = TorrentJob::new(
            db.clone(),
            folders.clone(),
            providers.torrents.clone(),
            patience.torrents,
            Arc::clone(&wake),
        );
        Arc::new(Self {
            torrents,
            wake,
            db,
            folders,
            providers,
            notices,
            patience,
            slots: Arc::new(Semaphore::new(WORKERS)),
            import_slots: Arc::new(Semaphore::new(IMPORTERS)),
            active: Mutex::default(),
            checking: AsyncMutex::new(()),
        })
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    /// Starts what was added to the table.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    /// Whether files can be fetched, and whether they can be recognised.
    pub fn abilities(&self) -> (bool, bool) {
        (self.can_fetch(), self.providers.sounds.is_some())
    }

    fn can_fetch(&self) -> bool {
        self.providers.sharing.get().is_some() || self.providers.torrents.get().is_some()
    }

    fn require_a_source(&self) -> Result<(), Refused> {
        let text = "Downloads are not set up. Add the address and key of a service to the settings";
        let refused = || Refused::Because(text.into());
        self.can_fetch().then_some(()).ok_or_else(refused)
    }

    /// Looks again at what was waiting, after a service was set up or changed.
    pub async fn connections_changed(&self) -> Result<(), DbError> {
        self.torrents.forget_searches().await;
        self.wake.notify_one();
        self.take_wanted().await
    }

    fn sharing(&self) -> Result<Arc<dyn FileSharing>, Refused> {
        let text = "Picking a file needs slskd. Add its address and API key to the settings";
        let sharing = self.providers.sharing.get();
        sharing.ok_or_else(|| Refused::Because(text.into()))
    }

    // What the user asks for.

    /// Searches for a song and lets the user pick a file. Answers the
    /// download's id.
    pub async fn search(&self, track: i64) -> Result<i64, Refused> {
        self.sharing()?;
        let started = self.db.write(move |tx| {
            let home = home::home_of(tx, track)?;
            let preferences = Preferences::load(tx)?;
            let existing = best_file(tx, home, &preferences)?.map(|(id, _)| id);
            insert(tx, home, "manual", true, existing)
        });
        let (id, _) = started.await?.ok_or(Refused::NotFound)?;
        self.wake.notify_one();
        Ok(id)
    }

    /// Searches for a copy to put in place of this file. The file stays until
    /// the new one is in the library. Answers the download's id.
    pub async fn replace(&self, file: i64) -> Result<i64, Refused> {
        self.sharing()?;
        let started = self.db.write(move |tx| {
            let Some((_, track, _)) = library_file(tx, file)? else {
                return Ok(Err(Refused::NotFound));
            };
            let Some(track) = track else {
                let text = "It is not known which song this file is. Correct its tags first";
                return Ok(Err(Refused::Because(text.into())));
            };
            // A download for the song can only take this file's place if it has
            // not started on another one.
            let busy: bool = tx.query_row(
                &format!(
                    "SELECT EXISTS (SELECT 1 FROM download WHERE track_id = ?1
                         AND state NOT IN {ENDED}
                         AND (import_path IS NOT NULL OR state NOT IN ('queued', 'choosing')
                              AND (existing_file_id IS NOT ?2 OR NOT is_picked)))"
                ),
                [track, file],
                |row| row.get(0),
            )?;
            if busy {
                return Ok(Err(Refused::Because(BUSY.into())));
            }
            let Some((id, _)) = insert(tx, track, "manual", true, Some(file))? else {
                return Ok(Err(Refused::NotFound));
            };
            tx.execute(
                "UPDATE download SET existing_file_id = ?2, is_picked = 1, reason = 'manual'
                 WHERE id = ?1",
                [id, file],
            )?;
            Ok(Ok(id))
        });
        let id = started.await??;
        self.wake.notify_one();
        Ok(id)
    }

    /// Moves a library file to the recycle bin because the user does not want
    /// it. If it was the song's last one, nothing fetches the song again by
    /// itself. Answers the entry in the recycle bin, if there was a file.
    pub async fn delete_file(&self, file: i64) -> Result<Option<i64>, Refused> {
        // Downloads for the song would bring it back, so they stop first.
        let stopped = self.db.write(move |tx| {
            let Some((path, track, is_missing)) = library_file(tx, file)? else {
                return Ok(Err(Refused::NotFound));
            };
            let importing: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM download
                     WHERE track_id = ?1 AND state = 'importing')",
                [track],
                |row| row.get(0),
            )?;
            if importing {
                return Ok(Err(Refused::Because(BUSY.into())));
            }
            let same_song = "SELECT id FROM track WHERE id = ?1
                 OR song_id = (SELECT song_id FROM track WHERE id = ?1)";
            let cancelled: Vec<i64> = tx
                .prepare(&format!(
                    "UPDATE download SET state = 'cancelled', error = NULL, updated_at = ?2
                     WHERE track_id IN ({same_song}) AND state NOT IN {ENDED} RETURNING id"
                ))?
                .query_map(params![track, unix_now()], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            tx.execute(
                &format!("DELETE FROM wanted WHERE track_id IN ({same_song})"),
                [track],
            )?;
            Ok(Ok((path, track, is_missing, cancelled)))
        });
        let (path, track, is_missing, cancelled) = stopped.await??;
        for id in cancelled {
            // A worker that is busy with it finds out by itself.
            if !self.lock().contains(&id) {
                self.clean_up(id).await?;
            }
        }

        let (db, folders) = (self.db.clone(), self.folders.clone());
        let removed = tokio::task::spawn_blocking(move || {
            let spot = Spot::music(&path)?;
            if is_missing && !folders.full(&spot).is_file() {
                // Nothing to recycle, only to forget.
                db.write_blocking(move |tx| tx.execute("DELETE FROM file WHERE id = ?1", [file]))?;
                return Ok(None);
            }
            moves::recycle(&db, &folders, file, "Deleted by you", None, None)?;
            let entry = db.read_blocking(move |c| {
                let sql = "SELECT id FROM recycled WHERE original_path = ?1
                           ORDER BY id DESC LIMIT 1";
                c.query_row(sql, [path], |row| row.get(0)).optional()
            })?;
            Ok::<_, MoveError>(entry)
        });
        let stopped = |_| Refused::Because("The app failed. Its log says why".into());
        let entry = removed.await.map_err(stopped)??;

        if let Some(track) = track {
            self.db
                .write(move |tx| {
                    if !home::is_owned(tx, track)? {
                        tx.execute(
                            "UPDATE track SET deleted_at = ?2 WHERE id = ?1",
                            [track, unix_now()],
                        )?;
                    }
                    Ok(())
                })
                .await?;
        }
        self.notices.tell();
        Ok(entry)
    }

    /// Fetches one of the files that a search found.
    pub async fn pick(&self, id: i64, place: usize) -> Result<(), Refused> {
        let picked = self.db.write(move |tx| {
            let Some(row) = load(tx, id)?.filter(|row| row.state == "choosing") else {
                return Ok(Err(Refused::NotFound));
            };
            let Some(one) = row.candidates.get(place) else {
                return Ok(Err(Refused::NotFound));
            };
            if one.offer.is_locked {
                let text = "This file is only shared with some people";
                return Ok(Err(Refused::Because(text.into())));
            }
            tx.execute(
                "UPDATE download SET state = 'transferring', place = ?2, size = ?3, updated_at = ?4
                 WHERE id = ?1",
                params![id, place, one.offer.size, unix_now()],
            )?;
            Ok(Ok(()))
        });
        picked.await??;
        self.wake.notify_one();
        Ok(())
    }

    pub async fn cancel(&self, id: i64) -> Result<(), Refused> {
        let cancelled = self.db.write(move |tx| {
            // An import takes a moment, and is not stopped halfway.
            let changed = tx.execute(
                "UPDATE download SET state = 'cancelled', error = NULL, updated_at = ?2
                 WHERE id = ?1 AND state IN
                     ('queued', 'searching', 'choosing', 'transferring', 'checking')",
                [id, unix_now()],
            )?;
            // The user does not want it now, so it is not tried again either.
            tx.execute(
                "DELETE FROM wanted WHERE ?2 AND track_id =
                     (SELECT track_id FROM download WHERE id = ?1)",
                params![id, changed > 0],
            )?;
            Ok(changed > 0)
        });
        if !cancelled.await? {
            return Err(Refused::Because("It is already over".into()));
        }
        // A worker that is busy with it finds out by itself.
        if !self.lock().contains(&id) {
            self.clean_up(id).await?;
        }
        Ok(())
    }

    /// Looks for a song now, and then again and again until it is found.
    pub async fn want(&self, track: i64) -> Result<(), Refused> {
        self.require_a_source()?;
        let wanted = self.db.write(move |tx| {
            let home = home::home_of(tx, track)?;
            if home::is_owned(tx, home)? {
                let text = "You have this song already";
                return Ok(Err(Refused::Because(text.into())));
            }
            home::want(tx, &[home], unix_now()).map(Ok)
        });
        wanted.await??;
        self.take_wanted().await?;
        Ok(())
    }

    /// Wants every song that an album lacks. Answers how many those are.
    pub async fn complete_album(&self, album: i64) -> Result<usize, Refused> {
        self.require_a_source()?;
        let songs = self.db.write(move |tx| {
            let target = home::target_of(tx, album)?;
            let songs = home::songs_to_complete(tx, target)?;
            home::want(tx, &songs, unix_now())?;
            Ok(songs.len())
        });
        let songs = songs.await?;
        self.take_wanted().await?;
        Ok(songs)
    }

    /// Whether there are torrents to pick from.
    pub fn has_torrents(&self) -> bool {
        self.providers.torrents.get().is_some()
    }

    fn torrents(&self) -> Result<&TorrentJob, Refused> {
        let torrents = self.has_torrents().then_some(&*self.torrents);
        torrents.ok_or_else(|| Refused::Because(NOT_SET_UP.into()))
    }

    /// Every torrent that a search for the album finds.
    pub async fn torrents_for(&self, album: i64) -> Result<Vec<JudgedTorrent>, Refused> {
        let torrents = self.torrents()?;
        let target = self.db.read(move |c| home::target_of(c, album)).await?;
        Ok(torrents.browse(target).await?)
    }

    /// Gets the album's missing songs from one of those.
    pub async fn pick_torrent(&self, album: i64, offer: &str) -> Result<Picked, Refused> {
        let torrents = self.torrents()?;
        let target = self.db.read(move |c| home::target_of(c, album)).await?;
        let active = self.lock().clone();
        let picked = torrents.pick(target, offer, active).await?;
        self.wake.notify_one();
        Ok(picked)
    }

    /// Imports a file from the quarantine, on the user's word.
    pub async fn import_anyway(&self, quarantine: i64) -> Result<(), Refused> {
        let started = self.db.write(move |tx| {
            let found = tx
                .query_row(
                    "SELECT track_id, path, reason, import_path IS NOT NULL, import_replaces
                     FROM quarantine WHERE id = ?1",
                    [quarantine],
                    |row| {
                        let track: Option<i64> = row.get(0)?;
                        let (path, reason): (String, String) = (row.get(1)?, row.get(2)?);
                        let replaces: Option<i64> = row.get(4)?;
                        Ok((track, path, reason, row.get::<_, bool>(3)?, replaces))
                    },
                )
                .optional()?;
            let Some((track, path, reason, is_import, replaces)) = found else {
                return Ok(Err(Refused::NotFound));
            };
            let Some(track) = track else {
                let text = "The song is no longer in the library's list";
                return Ok(Err(Refused::Because(text.into())));
            };
            let preferences = Preferences::load(tx)?;
            if !is_import && preferences.verification == Verification::Strict {
                return Ok(Err(Refused::Because(
                    "Strict verification requires a confirmed recording".into(),
                )));
            }
            if is_import && replaces.is_none() && has_file(tx, track)? {
                return Ok(Err(Refused::Because(HAVE_IT.into())));
            }
            let existing = if is_import {
                replaces
            } else {
                best_file(tx, track, &preferences)?.map(|(id, _)| id)
            };
            match insert(tx, track, "manual", true, existing)? {
                Some((id, true)) => {
                    tx.execute(
                        "UPDATE download SET state = 'importing', held_path = ?2,
                             verify_state = 'unverified', verify_reason = ?3,
                             (import_path, import_size, import_mtime_ns) =
                                 (SELECT import_path, import_size, import_mtime_ns
                                  FROM quarantine WHERE id = ?4)
                         WHERE id = ?1",
                        params![
                            id,
                            path,
                            format!("Imported on your word. {reason}"),
                            quarantine
                        ],
                    )?;
                    Ok(Ok(()))
                }
                _ => {
                    let text = "This song is being downloaded right now";
                    Ok(Err(Refused::Because(text.into())))
                }
            }
        });
        started.await??;
        self.wake.notify_one();
        Ok(())
    }

    // The background work.

    /// Goes on with what a restart interrupted, and then waits for work.
    pub async fn run(self: Arc<Self>) {
        let ended = self.db.read(|c| {
            let sql = format!(
                "SELECT id FROM download WHERE state IN {ENDED}
                     AND (transfer_id IS NOT NULL OR search_id IS NOT NULL)"
            );
            c.prepare(&sql)?.query_map([], |row| row.get(0))?.collect()
        });
        for id in ended.await.unwrap_or_else(|_| Vec::<i64>::new()) {
            if let Err(error) = self.clean_up(id).await {
                tracing::warn!(%error, "could not clean up after a download");
            }
        }
        // They stop together with this.
        let mut workers = JoinSet::new();
        workers.spawn(Arc::clone(&self.torrents).run());
        loop {
            if let Err(error) = self.start_waiting(&mut workers).await {
                tracing::error!(%error, "could not start the waiting downloads");
            }
            self.wake.notified().await;
            while workers.try_join_next().is_some() {}
        }
    }

    /// Looks through the wanted songs now and then.
    pub async fn watch_wanted(self: Arc<Self>) {
        let mut every = interval(LOOK_AT_WANTED);
        every.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            let done = match self.take_wanted().await {
                Ok(()) => self.take_upgrades().await,
                failed => failed,
            };
            if let Err(error) = done {
                tracing::error!(%error, "could not look through the wanted songs");
            }
        }
    }

    /// Starts downloads for the wanted songs whose time has come.
    pub async fn take_wanted(&self) -> Result<(), DbError> {
        if !self.can_fetch() {
            return Ok(());
        }
        self.db
            .write(|tx| {
                let due: Vec<i64> = tx
                    .prepare(&format!(
                        "SELECT track_id FROM wanted WHERE next_try_at <= ?1
                             AND NOT EXISTS (SELECT 1 FROM download
                                 WHERE download.track_id = wanted.track_id AND state NOT IN {ENDED})
                         ORDER BY next_try_at, added_at, track_id"
                    ))?
                    .query_map([unix_now()], |row| row.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                let mut started = 0;
                for track in due {
                    if home::is_owned(tx, track)? {
                        tx.execute("DELETE FROM wanted WHERE track_id = ?1", [track])?;
                    } else if started < WANTED_AT_ONCE {
                        insert(tx, track, "missing", false, None)?;
                        started += 1;
                    }
                }
                Ok(())
            })
            .await?;
        self.wake.notify_one();
        Ok(())
    }

    /// Starts downloads for songs whose files are not good enough.
    pub async fn take_upgrades(&self) -> Result<(), DbError> {
        // Without a fingerprint nothing could be replaced.
        if self.providers.sharing.get().is_none() || self.providers.sounds.is_none() {
            return Ok(());
        }
        self.db
            .write(|tx| {
                let preferences = Preferences::load(tx)?;
                if !preferences.upgrade {
                    return Ok(());
                }
                let running: usize = tx.query_row(
                    &format!(
                        "SELECT count(*) FROM download
                         WHERE reason = 'upgrade' AND state NOT IN {ENDED}"
                    ),
                    [],
                    |row| row.get(0),
                )?;
                let mut songs = tx.prepare(
                    "SELECT id, attempt_at, attempt_count, attempt_file_id FROM track
                     WHERE EXISTS (SELECT 1 FROM file WHERE track_id = track.id
                                       AND missing_since IS NULL)
                     ORDER BY coalesce(attempt_at, 0), id",
                )?;
                let mut songs = songs.query([])?;
                let (mut left, now) = (UPGRADES_AT_ONCE.saturating_sub(running), unix_now());
                while left > 0
                    && let Some(row) = songs.next()?
                {
                    let track: i64 = row.get(0)?;
                    let last = attempt(row, 1)?;
                    let Some((file, quality)) = best_file(tx, track, &preferences)? else {
                        continue;
                    };
                    if !preferences.is_good_enough(&quality)
                        && retry::is_due(last, Some(file), UPGRADE_WAIT, now)
                        && let Some((_, true)) = insert(tx, track, "upgrade", false, Some(file))?
                    {
                        left -= 1;
                    }
                }
                Ok(())
            })
            .await?;
        self.wake.notify_one();
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<i64>> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn start_waiting(self: &Arc<Self>, workers: &mut JoinSet<()>) -> Result<(), DbError> {
        let waiting: Vec<(i64, bool, bool)> = self
            .db
            .read(|c| {
                c.prepare(&format!(
                    "SELECT id, is_picked, import_path IS NOT NULL FROM download WHERE state IN {WORKING}
                         AND NOT (uses_torrents AND state = 'transferring')
                     ORDER BY is_picked DESC, state = 'queued', reason = 'upgrade', id"
                ))?
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
                .collect()
            })
            .await?;
        for (id, is_picked, is_import) in waiting {
            if self.lock().contains(&id) {
                continue;
            }
            // Somebody is waiting for what they picked, so it needs no slot.
            let slot = if is_picked && !is_import {
                None
            } else {
                let slots = if is_import {
                    &self.import_slots
                } else {
                    &self.slots
                };
                match Arc::clone(slots).try_acquire_owned() {
                    Ok(slot) => Some(slot),
                    Err(_) => continue,
                }
            };
            self.lock().insert(id);
            let working = Working(Arc::clone(self), id);
            workers.spawn(async move {
                working.0.work(id).await;
                drop(working);
                drop(slot);
            });
        }
        Ok(())
    }

    /// Does one step after another until there is nothing left to do.
    async fn work(&self, id: i64) {
        loop {
            let row = match self.db.read(move |c| load(c, id)).await {
                Ok(Some(row)) => row,
                Ok(None) => return,
                Err(error) => {
                    tracing::error!(%error, "could not read a download");
                    sleep(self.patience.outage).await;
                    return;
                }
            };
            let done = match row.state.as_str() {
                "queued" if row.original.is_some() => self.take_in(&row).await,
                "queued" | "searching" if row.uses_torrents => self.find_torrent(&row).await,
                // It goes on when the torrent has the file.
                "transferring" if row.uses_torrents => return,
                "queued" | "searching" => self.find_candidates(&row).await,
                "transferring" => self.transfer(&row).await,
                "checking" => self.check(&row).await,
                "importing" => self.import(&row).await,
                _ => return,
            };
            let ended = match done {
                Ok(()) => Ok(()),
                Err(Stop::Next { reason, same_user }) => {
                    self.try_next(&row, &reason, same_user).await
                }
                Err(Stop::Give(reason)) => self.end(&row, "failed", Some(reason)).await,
                Err(Stop::Cancelled) => self.clean_up(id).await,
                Err(Stop::Database(error)) => Err(error),
            };
            if let Err(error) = ended {
                // The row still says what to do, for after a restart.
                tracing::error!(id, %error, "a download stopped");
                // The next worker for it starts as soon as this one is gone.
                sleep(self.patience.outage).await;
                return;
            }
        }
    }

    /// Changes the row, unless the user cancelled it meanwhile.
    async fn save<F>(&self, id: i64, change: F) -> Result<(), Stop>
    where
        F: FnOnce(&Transaction<'_>) -> rusqlite::Result<usize> + Send + 'static,
    {
        let is_running = self.db.write(move |tx| {
            let sql = format!("SELECT state NOT IN {ENDED} FROM download WHERE id = ?1");
            let is_running = tx.query_row(&sql, [id], |row| row.get(0)).optional()?;
            if is_running != Some(true) {
                return Ok(false);
            }
            change(tx)?;
            tx.execute(
                "UPDATE download SET updated_at = ?2 WHERE id = ?1",
                [id, unix_now()],
            )?;
            Ok(true)
        });
        if is_running.await? {
            Ok(())
        } else {
            Err(Stop::Cancelled)
        }
    }

    fn require_sharing(&self) -> Result<Arc<dyn FileSharing>, Stop> {
        let sharing = self.providers.sharing.get();
        sharing.ok_or_else(|| Stop::Give("Downloads are not set up".into()))
    }

    /// Waits for a service to come back. The page shows why nothing happens.
    async fn sit_out(&self, id: i64, name: &str, error: &ProviderError) -> Result<(), Stop> {
        let text = format!("{name}: {error}");
        self.save(id, move |tx| {
            let sql = "UPDATE download SET error = ?2 WHERE id = ?1";
            tx.execute(sql, params![id, text])
        })
        .await?;
        sleep(self.patience.outage).await;
        Ok(())
    }

    /// Gives a file from the import folder a second name to work on. The original
    /// keeps its place and its content until the import is done.
    async fn take_in(&self, row: &Row) -> Result<(), Stop> {
        let Some(original) = row.original.clone() else {
            return Err(Stop::Give("The file is not known".into()));
        };
        let id = row.id;
        let held = original.held(id);
        let (folders, to) = (self.folders.clone(), held.clone());
        blocking(move || {
            if !original.is_unchanged(&folders) {
                return Err(MoveError::Failed(
                    "The file was changed or removed. Look through the import folder again".into(),
                ));
            }
            let from = folders.import.join(&original.path);
            let to = folders.work().join(to);
            let ready = to
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| {
                    // What a crash left halfway.
                    let _ = fs::remove_file(&to);
                    // Not every volume can do it, and it cannot leave one.
                    fs::hard_link(&from, &to).or_else(|_| moves::copy_checked(&from, &to))
                });
            lyrics::remove(&to);
            lyrics::follow(&from, &to, true);
            ready.map_err(|error| MoveError::Failed(format!("The file cannot be read: {error}")))
        })
        .await?;
        self.save(id, move |tx| {
            tx.execute(
                "UPDATE download SET state = 'checking', held_path = ?2 WHERE id = ?1",
                params![id, held],
            )
        })
        .await
    }

    /// Removes the original once its copy is in the library. Answers what is
    /// wrong if it stays.
    async fn remove_original(
        &self,
        original: Original,
        place: Option<LibraryPath>,
    ) -> Result<Option<String>, DbError> {
        let (folders, file) = (self.folders.clone(), original.clone());
        let removed = tokio::task::spawn_blocking(move || {
            if !file.is_unchanged(&folders) {
                // Not the file that was imported, or gone already.
                return Ok(());
            }
            let full = folders.import.join(&file.path);
            fs::remove_file(&full)?;
            if let Some(place) = place {
                lyrics::remove_copied(&full, &folders.music.join(place.as_str()));
            }
            moves::remove_empty_folders(&folders.import, &file.path);
            Ok::<_, std::io::Error>(())
        });
        let trouble = match removed.await {
            Ok(Ok(())) => None,
            Ok(Err(error)) => Some(format!("Imported, but the original stays: {error}")),
            Err(_) => Some("Imported, but the original stays".to_owned()),
        };
        if trouble.is_none() {
            self.db
                .write(move |tx| {
                    tx.execute("DELETE FROM import_file WHERE path = ?1", [original.path])?;
                    tx.execute(incoming::REMOVE_EMPTY, [])
                })
                .await?;
        }
        Ok(trouble)
    }

    async fn find_candidates(&self, row: &Row) -> Result<(), Stop> {
        if self.providers.sharing.get().is_none() && self.turn_to_torrents(row).await? {
            return Ok(());
        }
        let sharing = self.require_sharing()?;
        let id = row.id;
        if let Some(old) = &row.search {
            let _ = sharing.drop_search(old).await;
        }
        let Some(track) = row.track else {
            return Err(Stop::Give("The song is no longer listed".into()));
        };
        let existing = row.existing;
        let read = self.db.read(move |c| {
            let preferences = Preferences::load(c)?;
            let wish = wish(c, id, track, existing)?;
            Ok(wish.map(|wish| (wish, preferences)))
        });
        let Some((wish, preferences)) = read.await? else {
            return Err(Stop::Give("The song is no longer listed".into()));
        };
        let mut offers = Vec::new();
        let mut ranked = Vec::new();
        for (count, text) in queries(&wish).into_iter().enumerate() {
            let search = search_id(id, count);
            let saved = search.clone();
            self.save(id, move |tx| {
                tx.execute(
                    "UPDATE download SET state = 'searching', search_id = ?2 WHERE id = ?1",
                    params![id, saved],
                )
            })
            .await?;
            let found = loop {
                match sharing.search(&search, &text).await {
                    Outcome::Results(found) => break found,
                    Outcome::Empty => break Vec::new(),
                    Outcome::AccessError(error) => {
                        self.sit_out(id, sharing.name(), &error).await?;
                    }
                }
            };
            for offer in found {
                let is_known = |known: &crate::rules::search::Offer| {
                    known.user == offer.user && known.path == offer.path
                };
                if !offers.iter().any(is_known) {
                    offers.push(offer);
                }
            }
            ranked = rank(&wish, offers.clone(), &preferences.targets);
            for item in &mut ranked {
                let offer = &item.offer;
                if preferences.too_large(
                    offer.size,
                    &offer.quality.format,
                    wish.seconds.or(offer.seconds),
                ) {
                    item.refusal = Some("Exceeds the track size limit".into());
                }
            }
            ranked.sort_by_key(|item| item.refusal.is_some());
            if ranked.first().is_some_and(|best| best.refusal.is_none()) {
                break;
            }
        }
        let first = ranked.first().filter(|best| best.refusal.is_none());
        let size = first.map(|best| best.offer.size);
        let (is_picked, is_found) = (row.is_picked, first.is_some());
        let candidates = serde_json::json!(ranked).to_string();
        self.save(id, move |tx| {
            tx.execute(
                "UPDATE download SET state = ?2, candidates = ?3, place = 0, size = ?4,
                     search_id = NULL, error = NULL WHERE id = ?1",
                params![
                    id,
                    if is_picked {
                        "choosing"
                    } else {
                        "transferring"
                    },
                    candidates,
                    size
                ],
            )
        })
        .await?;
        if is_picked || is_found {
            Ok(())
        } else {
            if self.turn_to_torrents(row).await? {
                return Ok(());
            }
            let count = ranked.len();
            Err(Stop::Give(if count == 0 {
                "Nobody shares it right now".into()
            } else {
                "None of the files that were found fits".into()
            }))
        }
    }

    /// Looks among torrents for a missing song that nobody shares. False if that
    /// is not possible, or was done.
    async fn turn_to_torrents(&self, row: &Row) -> Result<bool, DbError> {
        // Upgrades would fetch whole albums that the user has, and a picked
        // file is never replaced by another.
        let is_missing = row.reason == "missing" && !row.is_picked && !row.uses_torrents;
        if self.providers.torrents.get().is_none() || !is_missing {
            return Ok(false);
        }
        self.clean_up(row.id).await?;
        let id = row.id;
        let turn = self.db.write(move |tx| {
            tx.execute(
                &format!(
                    "UPDATE download SET state = 'searching', uses_torrents = 1, candidates = NULL,
                         place = 0, size = NULL, done_bytes = 0, queue_place = NULL,
                         held_path = NULL, error = NULL, updated_at = ?2
                     WHERE id = ?1 AND state NOT IN {ENDED}"
                ),
                [id, unix_now()],
            )
        });
        turn.await?;
        Ok(true)
    }

    async fn find_torrent(&self, row: &Row) -> Result<(), Stop> {
        let Some(track) = row.track else {
            return Err(Stop::Give("The song cannot be looked for".into()));
        };
        // The user's torrent did not work out. It is not for us to take another.
        if row.is_picked {
            let why = row.error.clone();
            return Err(Stop::Give(
                why.unwrap_or_else(|| "The torrent you picked did not work".into()),
            ));
        }
        loop {
            match self.torrents.attach(row.id, track).await? {
                Attached::Yes => return Ok(()),
                Attached::No(reason) => return Err(Stop::Give(reason)),
                Attached::Outage(name, error) => self.sit_out(row.id, name, &error).await?,
            }
        }
    }

    async fn transfer(&self, row: &Row) -> Result<(), Stop> {
        let sharing = self.require_sharing()?;
        let Some(candidate) = row.candidate() else {
            return Err(Stop::Give("Nothing was picked".into()));
        };
        let offer = &candidate.offer;
        // Saved candidates can predate a settings change or a restart.
        if !row.is_picked && row.transfer.is_none() {
            let (Some(track), existing) = (row.track, row.existing) else {
                return Err(Stop::Give("The song is no longer listed".into()));
            };
            let (preferences, seconds) = self
                .db
                .read(move |c| Ok((Preferences::load(c)?, track_seconds(c, track, existing)?)))
                .await?;
            if preferences.too_large(offer.size, &offer.quality.format, seconds.or(offer.seconds)) {
                return Err(Stop::Next {
                    reason: "Exceeds the track size limit".into(),
                    same_user: false,
                });
            }
        }
        let held = self.held_path(row, &offer.path)?;
        // A crash can come between putting it there and saving so.
        if !self.has_size(&held, offer.size) {
            let transfer = self.start_transfer(row, &*sharing).await?;
            self.watch_transfer(row, &*sharing, &transfer).await?;
            self.hold(&offer.path, offer.size, &held).await?;
            let _ = sharing.drop_transfer(&offer.user, &transfer).await;
        }
        let id = row.id;
        self.save(id, move |tx| {
            tx.execute(
                "UPDATE download SET state = 'checking', held_path = ?2, transfer_id = NULL,
                     asked_at = NULL, queue_place = NULL, error = NULL WHERE id = ?1",
                params![id, held],
            )
        })
        .await
    }

    /// Asks for the file, unless that was done before a restart. Answers the
    /// transfer's id.
    async fn start_transfer(&self, row: &Row, sharing: &dyn FileSharing) -> Result<String, Stop> {
        let Some(offer) = row.candidate().map(|one| &one.offer) else {
            return Err(Stop::Give("Nothing was picked".into()));
        };
        if let Some(transfer) = &row.transfer {
            return Ok(transfer.clone());
        }
        let id = row.id;
        let (user, path) = (offer.user.as_str(), offer.path.as_str());
        let mut asked_at = row.asked_at;
        let transfer = loop {
            let since = asked_at.unwrap_or(i64::MAX);
            let outage = match sharing.find_transfer(user, path, since).await {
                Outcome::Results(_) if asked_at.is_none() => {
                    let reason = format!("{} is fetching this file for you", sharing.name());
                    return Err(Stop::Next {
                        reason,
                        same_user: false,
                    });
                }
                Outcome::Results(transfer) => break transfer.id,
                Outcome::AccessError(error) => Some(error),
                Outcome::Empty => {
                    if asked_at.is_none() {
                        let now = unix_now();
                        // Saved first: after a crash, the transfer is looked for.
                        self.save(id, move |tx| {
                            let sql = "UPDATE download SET asked_at = ?2 WHERE id = ?1";
                            tx.execute(sql, [id, now])
                        })
                        .await?;
                        // The clocks can differ by a little.
                        asked_at = Some(now - 5);
                    }
                    match sharing.request(user, path, offer.size).await {
                        Ok(Some(transfer)) => break transfer,
                        Err(ProviderError::BadResponse(reason)) => {
                            return Err(Stop::Next {
                                reason,
                                same_user: true,
                            });
                        }
                        Err(error) => Some(error),
                        Ok(None) => {
                            // It did not say, so it is looked for once.
                            sleep(self.patience.poll).await;
                            let since = asked_at.unwrap_or(0);
                            match sharing.find_transfer(user, path, since).await {
                                Outcome::Results(transfer) => break transfer.id,
                                Outcome::Empty => {
                                    return Err(Stop::Next {
                                        reason: "The request was not taken".into(),
                                        same_user: true,
                                    });
                                }
                                Outcome::AccessError(error) => Some(error),
                            }
                        }
                    }
                }
            };
            if let Some(error) = outage {
                self.sit_out(id, sharing.name(), &error).await?;
            }
        };
        let saved = transfer.clone();
        self.save(id, move |tx| {
            let sql = "UPDATE download SET transfer_id = ?2, error = NULL WHERE id = ?1";
            tx.execute(sql, params![id, saved])
        })
        .await?;
        Ok(transfer)
    }

    async fn watch_transfer(
        &self,
        row: &Row,
        sharing: &dyn FileSharing,
        transfer: &str,
    ) -> Result<(), Stop> {
        let id = row.id;
        let user = row.candidate().map_or("", |one| &one.offer.user);
        let patience = if row.is_picked {
            self.patience.picked
        } else {
            self.patience.queued
        };
        let mut last: Option<Transfer> = None;
        let mut changed_at = Instant::now();
        loop {
            let now = match sharing.transfer(user, transfer).await {
                Outcome::Results(now) => now,
                Outcome::Empty => {
                    return Err(Stop::Next {
                        reason: format!("It was removed in {}", sharing.name()),
                        same_user: false,
                    });
                }
                Outcome::AccessError(error) => {
                    self.sit_out(id, sharing.name(), &error).await?;
                    changed_at = Instant::now();
                    continue;
                }
            };
            let is_new = last.as_ref() != Some(&now);
            if last.as_ref().is_none_or(|last| last.done != now.done) {
                changed_at = Instant::now();
            }
            let place = match now.state {
                TransferState::Waiting(place) => place,
                _ => None,
            };
            // Also finds out whether the user cancelled.
            let done = i64::try_from(now.done).unwrap_or(i64::MAX);
            self.save(id, move |tx| {
                if !is_new {
                    return Ok(0);
                }
                tx.execute(
                    "UPDATE download SET done_bytes = ?2, queue_place = ?3, error = NULL
                     WHERE id = ?1",
                    params![id, done, place],
                )
            })
            .await?;
            let waited = changed_at.elapsed();
            let reason = match &now.state {
                TransferState::Finished => return Ok(()),
                TransferState::Failed(reason) => Some(reason.clone()),
                TransferState::Waiting(_) if waited > patience => {
                    Some("It waited too long in the other side's queue".into())
                }
                TransferState::Running if waited > self.patience.stalled => {
                    Some("The transfer stopped".into())
                }
                _ => None,
            };
            if let Some(reason) = reason {
                return Err(Stop::Next {
                    reason,
                    same_user: true,
                });
            }
            last = Some(now);
            sleep(self.patience.poll).await;
        }
    }

    /// The same place each time, so that the file is found after a crash.
    fn held_path(&self, row: &Row, path: &str) -> Result<String, Stop> {
        let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
        let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
        let ending = ending.to_lowercase();
        if !tags::is_audio(&format!("x.{ending}")) {
            return Err(Stop::Next {
                reason: format!("{ending} is no kind of music file"),
                same_user: false,
            });
        }
        Ok(holding(&format!("{}-{}.{ending}", row.id, row.place)))
    }

    fn has_size(&self, held: &str, size: u64) -> bool {
        let details = fs::metadata(self.folders.work().join(held));
        details.is_ok_and(|details| details.len() == size)
    }

    /// Takes the finished file out of the downloads folder.
    async fn hold(&self, path: &str, size: u64, held: &str) -> Result<(), Stop> {
        let to = self.folders.work().join(held);
        for _ in 0..10 {
            let (folder, path, to) = (self.folders.downloads.clone(), path.to_owned(), to.clone());
            let task = tokio::task::spawn_blocking(move || {
                let Some(from) = find_download(&folder, &path, size) else {
                    return Ok(false);
                };
                if let Some(parent) = to.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::rename(&from, &to)?;
                // The service made this folder for the file.
                if let Some(parent) = from.parent().filter(|parent| *parent != folder) {
                    let _ = fs::remove_dir(parent);
                }
                Ok::<_, std::io::Error>(true)
            });
            match task.await {
                Ok(Ok(true)) => return Ok(()),
                Ok(Ok(false)) => {}
                Ok(Err(error)) => {
                    return Err(Stop::Give(format!(
                        "Cannot move the finished file: {error}"
                    )));
                }
                Err(_) => return Err(Stop::Give("The app failed. Its log says why".into())),
            }
            // It says that it is done just before the file is in place.
            sleep(self.patience.poll).await;
        }
        Err(Stop::Give(format!(
            "The transfer is done, but the file is not in {}. Is this the folder that slskd \
             downloads to?",
            self.folders.downloads.display()
        )))
    }

    /// What the user asked to have written beyond the names.
    async fn extras(
        &self,
        held: &str,
        preferences: &Preferences,
        genres: Vec<String>,
    ) -> Result<Extras, Stop> {
        let genres = if preferences.genres {
            genres
        } else {
            Vec::new()
        };
        // Opus states its gain in another way, which is not written.
        let is_measured = preferences.replaygain && !held.ends_with(".opus");
        let gain = if is_measured {
            let file = self.folders.work().join(held);
            // A song without it is a good song all the same.
            match measure::replay_gain(&file).await {
                Ok(gain) => gain,
                Err(error) => {
                    tracing::warn!(held, %error, "could not measure the loudness");
                    None
                }
            }
        } else {
            None
        };
        Ok(Extras { genres, gain })
    }

    /// Decides whether the file is the song, and good enough.
    async fn check(&self, row: &Row) -> Result<(), Stop> {
        let (Some(held), Some(track)) = (row.held.clone(), row.track) else {
            return Err(Stop::Give("The song is no longer listed".into()));
        };
        let _turn = self.checking.lock().await;
        let file = self.folders.work().join(&held);
        if !file.is_file() {
            // It was put aside just before a restart.
            return Err(Stop::Next {
                reason: "It did not pass its check".into(),
                same_user: false,
            });
        }
        let existing = row.existing;
        let found = self.db.read(move |c| {
            let preferences = Preferences::load(c)?;
            let existing = match existing {
                Some(id) => c
                    .query_row(
                        "SELECT format, bitrate, sample_rate, bit_depth FROM file WHERE id = ?1",
                        [id],
                        |row| {
                            Ok(Quality {
                                format: row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                                bitrate: row.get(1)?,
                                sample_rate: row.get(2)?,
                                bit_depth: row.get(3)?,
                            })
                        },
                    )
                    .optional()?,
                None => None,
            };
            let song = c
                .query_row(
                    "SELECT track.title, artist_credit, duration_ms, artist.aliases FROM track
                     JOIN album ON album.id = album_id JOIN artist ON artist.id = artist_id
                     WHERE track.id = ?1",
                    [track],
                    |row| {
                        let aliases: Option<String> = row.get(3)?;
                        Ok(Song {
                            title: row.get(0)?,
                            artist: row.get(1)?,
                            seconds: row.get::<_, Option<f64>>(2)?.map(|ms| ms / 1000.0),
                            aliases: aliases.map(|a| catalogue::list(&a)).unwrap_or_default(),
                        })
                    },
                )
                .optional()?;
            Ok((preferences, existing, song))
        });
        let (preferences, existing, song) = found.await?;
        let Some(song) = song else {
            return Err(Stop::Give("The song is no longer listed".into()));
        };
        let checked = Self::examine(&self.providers, &file, &song).await?;
        let is_upgrade = row.reason == "upgrade";
        let id = row.id;
        let bad = match checked {
            Checked::Bad(reason) => reason,
            Checked::Good {
                quality,
                is_sure,
                reason,
            } => {
                let is_worse = existing
                    .as_ref()
                    .is_some_and(|existing| !preferences.is_better(existing, &quality));
                if is_upgrade && is_worse {
                    format!(
                        "It is no better than the file you have: {}",
                        quality.label()
                    )
                } else if !is_sure
                    && row.original.is_none()
                    && preferences.verification != Verification::Permissive
                {
                    format!("Needs review: {reason}")
                } else if is_upgrade && !is_sure {
                    format!("Not sure enough to replace a file: {reason}")
                } else {
                    let state = if is_sure { "verified" } else { "unverified" };
                    return self
                        .save(id, move |tx| {
                            tx.execute(
                                "UPDATE download SET state = 'importing', verify_state = ?2,
                                     verify_reason = ?3 WHERE id = ?1",
                                params![id, state, reason],
                            )
                        })
                        .await;
                }
            }
        };
        let (db, folders, text) = (self.db.clone(), self.folders.clone(), bad.clone());
        let path = row.original.as_ref().map(|original| &original.path);
        let name = path.or(row.candidate().map(|one| &one.offer.path));
        let name = name.map(|path| {
            let name = path.rsplit(['\\', '/']).next();
            crate::rules::naming::safe_name(name.unwrap_or_default())
        });
        let name = name.unwrap_or_else(|| "file".into());
        blocking(move || moves::quarantine(&db, &folders, id, &held, &name, &text)).await?;
        if bad.starts_with("Needs review:") && self.providers.sounds.is_none() {
            return Err(Stop::Give(bad));
        }
        Err(Stop::Next {
            reason: bad,
            same_user: false,
        })
    }

    /// Check indexed audio without importing, moving or quarantining it.
    pub async fn verify_library(
        db: &Db,
        providers: &Providers,
        music: &Path,
    ) -> anyhow::Result<()> {
        let root = music.canonicalize()?;
        let mut last_id = 0;
        loop {
            let next = db
                .read(move |c| {
                    c.query_row(
                        "SELECT f.id, f.path, coalesce(t.title, ''), coalesce(t.artist_credit, '')
                     FROM file f LEFT JOIN track t ON t.id = f.track_id
                     WHERE f.id > ?1 AND f.missing_since IS NULL AND f.verify_state = 'unchecked'
                     ORDER BY f.id LIMIT 1",
                        [last_id],
                        |row| {
                            Ok((
                                row.get::<_, i64>(0)?,
                                row.get::<_, String>(1)?,
                                row.get::<_, String>(2)?,
                                row.get::<_, String>(3)?,
                            ))
                        },
                    )
                    .optional()
                })
                .await?;
            let Some((id, path, title, artist)) = next else {
                break;
            };
            last_id = id;
            let path = LibraryPath::new(path)?;
            let full = root.join(path.as_str());
            let full = match full.canonicalize() {
                Ok(full) if full.starts_with(&root) => full,
                _ => continue,
            };
            let song = Song {
                title,
                artist,
                seconds: None,
                aliases: Vec::new(),
            };
            let (state, reason) = match Self::examine(providers, &full, &song).await {
                Ok(Checked::Good {
                    is_sure: true,
                    reason,
                    ..
                }) => ("verified", reason),
                Ok(Checked::Good { reason, .. }) => ("unverified", reason),
                Ok(Checked::Bad(reason)) => ("failed", reason),
                Err(_) => anyhow::bail!("Could not complete the audio check for file {id}"),
            };
            db.write(move |c| {
                c.execute(
                    "UPDATE file SET verify_state = ?2, verify_reason = ?3
                     WHERE id = ?1 AND path = ?4 AND verify_state = 'unchecked'",
                    params![id, state, reason, path.as_str()],
                )?;
                Ok(())
            })
            .await?;
        }
        Ok(())
    }

    async fn examine(providers: &Providers, file: &Path, song: &Song) -> Result<Checked, Stop> {
        let bad = |reason: String| Ok(Checked::Bad(reason));
        let path = file.to_owned();
        let read = tokio::task::spawn_blocking(move || tags::read(&path)).await;
        let info = match read {
            Ok(Ok((info, _))) => info,
            Ok(Err(error)) => return bad(format!("It cannot be read: {error}")),
            Err(_) => return Err(Stop::Give("The app failed. Its log says why".into())),
        };
        let ending = file.extension().unwrap_or_default().to_string_lossy();
        if !fits_ending(info.format, &ending) {
            let format = info.format.to_uppercase();
            return bad(format!(
                "It says {}, but it is {format}",
                ending.to_uppercase()
            ));
        }
        let quality = Quality {
            format: info.format.to_owned(),
            bitrate: info.bitrate,
            sample_rate: info.sample_rate,
            bit_depth: info.bit_depth.map(u32::from),
        };
        let seconds = match measure::decode(file).await {
            Ok(seconds) => seconds,
            Err(measure::MeasureError::Unreadable(reason)) => {
                return bad(format!("It is damaged: {reason}"));
            }
            Err(error) => return Err(Stop::Give(error.to_string())),
        };
        let stated = info.duration_ms as f64 / 1000.0;
        if seconds + 3.0 < stated {
            return bad(format!(
                "It breaks off after {seconds:.0} of {stated:.0} seconds"
            ));
        }
        let whole = |seconds: f64| seconds.round() as u32;
        if let Some(reason) = wrong_length(song.seconds.map(whole), Some(whole(seconds))) {
            return bad(reason);
        }
        if is_lossless(info.format) {
            let rate = info.sample_rate.unwrap_or(0);
            // What cannot be measured is no proof of anything.
            let levels = measure::levels(file, seconds, rate)
                .await
                .unwrap_or_default();
            if let Some(reason) = lossless::fake_reason(&levels) {
                return bad(reason);
            }
        }
        let good = |is_sure, reason: String| {
            Ok(Checked::Good {
                quality,
                is_sure,
                reason,
            })
        };
        let Some(sounds) = providers.sounds.as_deref() else {
            return good(false, "Fingerprint checks are not set up".into());
        };
        let print = match measure::fingerprint(file).await {
            Ok(print) => print,
            Err(error) => return good(false, format!("No fingerprint: {error}")),
        };
        let mut recordings = match sounds.identify(&print, whole(seconds)).await {
            Outcome::Results(recordings) => recordings,
            Outcome::Empty => Vec::new(),
            Outcome::AccessError(error) => {
                return good(false, format!("{} did not answer: {error}", sounds.name()));
            }
        };
        let scores = recordings.iter().filter_map(|recording| recording.score);
        let score = scores.fold(0.0, f64::max);
        let wanted = Wanted {
            title: &song.title,
            artist: &song.artist,
            artist_aliases: &song.aliases,
            seconds: song.seconds,
            file_seconds: Some(seconds),
        };
        let mut judgement = if score < crate::rules::verify::TRUSTED_SCORE {
            judge(&wanted, &[], 0.0)
        } else {
            judge(&wanted, &recordings, score)
        };
        if judgement.verdict == Verdict::Fail {
            // Before it is thrown out, is the song known by this name too?
            let mut asked: Vec<String> = Vec::new();
            for recording in recordings.iter_mut().filter(|r| r.score == Some(score)) {
                if asked.len() == 3 {
                    break;
                }
                let titles = providers.recordings.other_titles(&recording.id).await;
                if let Outcome::Results(titles) = titles {
                    recording.other_titles = titles;
                }
                asked.push(recording.id.clone());
            }
            judgement = judge(&wanted, &recordings, score);
        }
        let reason = capitalised(&judgement.reason);
        match judgement.verdict {
            Verdict::Pass => good(true, reason),
            Verdict::Unsure => good(false, reason),
            Verdict::Fail => bad(reason),
        }
    }

    /// Tags the file and moves it into the library.
    async fn import(&self, row: &Row) -> Result<(), Stop> {
        let (Some(held), Some(track)) = (row.held.clone(), row.track) else {
            return Err(Stop::Give("The song is no longer listed".into()));
        };
        let id = row.id;
        let read = self.db.read(move |c| {
            let is_moved: bool = c.query_row(
                "SELECT EXISTS (SELECT 1 FROM file_op
                     WHERE download_id = ?1 AND kind = 'import' AND state = 'done')",
                [id],
                |row| row.get(0),
            )?;
            Ok((
                is_moved,
                has_file(c, track)?,
                Sheet::of_track(c, track)?,
                Preferences::load(c)?,
                genres_of(c, track)?,
            ))
        });
        let (is_moved, is_owned, sheet, preferences, genres) = read.await?;
        let template = preferences.template.clone();
        let is_import = row.original.is_some();
        if is_import && !is_moved && is_owned && row.existing.is_none() {
            // It came after the user saw what would happen.
            return Err(Stop::Give(HAVE_IT.into()));
        }
        let Some(sheet) = sheet else {
            return Err(Stop::Give("The song is no longer listed".into()));
        };
        if !is_moved {
            let cover = match &sheet.cover_url {
                Some(url) => match self.providers.pictures.picture(url).await {
                    Outcome::Results(bytes) => Some(Cover(bytes)),
                    _ => None,
                },
                None => None,
            };
            let extras = self.extras(&held, &preferences, genres).await?;
            let (db, folders) = (self.db.clone(), self.folders.clone());
            let (existing, uses_torrents) = (row.existing, row.uses_torrents);
            blocking(move || {
                let song = bring_in(
                    &db,
                    &folders,
                    id,
                    track,
                    &held,
                    &sheet,
                    &template,
                    cover,
                    &extras,
                    existing,
                    is_import,
                    uses_torrents,
                );
                if let Err(error) = &song
                    && !held.starts_with("quarantine/")
                    && folders.work().join(&held).is_file()
                {
                    // It is a good file, so it waits there for a second try.
                    let reason = format!("It could not be moved into the library: {error}");
                    let name = held.rsplit('/').next().unwrap_or_default();
                    moves::quarantine(&db, &folders, id, &held, name, &reason)?;
                }
                song
            })
            .await?;
        }
        // The old file goes once the new one is there. Asked again, because it is
        // gone already if the new one has its name, and then the new one can
        // have its id too.
        let read = self.db.read(move |c| {
            let sql = "SELECT existing_file_id,
                           (SELECT to_path FROM file_op
                            WHERE download_id = ?1 AND kind = 'import' AND state = 'done')
                       FROM download WHERE id = ?1";
            c.query_row(sql, [id], |row| {
                Ok((
                    row.get::<_, Option<i64>>(0)?,
                    row.get::<_, Option<String>>(1)?,
                ))
            })
        });
        let (existing, place) = read.await?;
        let place = match place.map(|place| Spot::parse(&place)).transpose()? {
            Some(Spot::Music(path)) => Some(path),
            _ => None,
        };
        if let Some(existing) = existing {
            let (db, folders, heir) = (self.db.clone(), self.folders.clone(), place.clone());
            blocking(move || {
                let reason = replaced(is_import);
                moves::recycle(&db, &folders, existing, reason, None, heir.as_ref())
            })
            .await?;
        }
        self.db
            .write(move |tx| {
                tx.execute("DELETE FROM wanted WHERE track_id = ?1", [track])?;
                if Preferences::load(tx)?.lyrics {
                    lyrics::want(tx, track)?;
                }
                tx.execute(
                    "UPDATE track SET attempt_at = NULL, attempt_count = 0, attempt_file_id = NULL
                     WHERE id = ?1",
                    [track],
                )
            })
            .await?;
        self.notices.tell();
        let trouble = match &row.original {
            Some(original) => self.remove_original(original.clone(), place).await?,
            None => None,
        };
        self.end(row, "done", trouble).await?;
        Ok(())
    }

    /// Goes on with the next best file.
    async fn try_next(&self, row: &Row, reason: &str, same_user: bool) -> Result<(), DbError> {
        if row.uses_torrents {
            // The next torrent, if there is one.
            let (id, reason) = (row.id, reason.to_owned());
            let again = self.db.write(move |tx| {
                tx.execute(
                    &format!(
                        "UPDATE download SET state = 'searching', held_path = NULL, error = ?2,
                             updated_at = ?3 WHERE id = ?1 AND state NOT IN {ENDED}"
                    ),
                    params![id, reason, unix_now()],
                )
            });
            return again.await.map(|_| ());
        }
        self.drop_transfer(row).await;
        let user = row.candidate().map(|one| one.offer.user.clone());
        let next = row
            .candidates
            .iter()
            .enumerate()
            .skip(row.place + 1)
            .take_while(|(_, one)| one.refusal.is_none())
            .find(|(_, one)| !same_user || Some(&one.offer.user) != user.as_ref());
        // Places that were skipped count too, or a long queue of one person's
        // files would take a day.
        let next = next.filter(|(place, _)| !row.is_picked && *place < TRIES * 2);
        let tried = self.tried(row.id).await?;
        let Some((place, one)) = next.filter(|_| tried + 1 < TRIES) else {
            if self.turn_to_torrents(row).await? {
                return Ok(());
            }
            return self.end(row, "failed", Some(reason.to_owned())).await;
        };
        let (id, size, reason) = (row.id, one.offer.size, reason.to_owned());
        self.db
            .write(move |tx| {
                tx.execute(
                    &format!(
                        "UPDATE download SET state = 'transferring', place = ?2, size = ?3,
                             transfer_id = NULL, asked_at = NULL, held_path = NULL, done_bytes = 0,
                             queue_place = NULL, error = ?4, updated_at = ?5
                         WHERE id = ?1 AND state NOT IN {ENDED}"
                    ),
                    params![id, place, size, reason, unix_now()],
                )
            })
            .await?;
        Ok(())
    }

    /// Files of this download that failed their check.
    async fn tried(&self, id: i64) -> Result<usize, DbError> {
        self.db
            .read(move |c| {
                c.query_row(
                    "SELECT count(*) FROM file_op WHERE download_id = ?1 AND kind = 'quarantine'
                         AND state = 'done'",
                    [id],
                    |row| row.get(0),
                )
            })
            .await
    }

    async fn end(&self, row: &Row, state: &str, error: Option<String>) -> Result<(), DbError> {
        let is_bad = state == "failed" && self.tried(row.id).await? > 0;
        let state = if is_bad { "quarantined" } else { state }.to_owned();
        tracing::info!(id = row.id, state, error, "a download ended");
        let (id, track, reason, existing) = (row.id, row.track, row.reason.clone(), row.existing);
        self.db
            .write(move |tx| {
                let now = unix_now();
                let changed = tx.execute(
                    &format!(
                        "UPDATE download SET state = ?2, error = ?3, queue_place = NULL,
                             updated_at = ?4 WHERE id = ?1 AND state NOT IN {ENDED}"
                    ),
                    params![id, state, error, now],
                )?;
                if changed > 0 && state != "done" {
                    wait_longer(tx, track, &reason, existing, now)?;
                }
                Ok(())
            })
            .await?;
        self.clean_up(row.id).await
    }

    async fn drop_transfer(&self, row: &Row) {
        let sharing = self.providers.sharing.get();
        let candidate = row.candidate();
        let (Some(sharing), Some(one)) = (sharing, candidate) else {
            return;
        };
        let transfer = match (&row.transfer, row.asked_at) {
            (Some(transfer), _) => Some(transfer.clone()),
            (None, Some(asked_at)) => {
                let (user, path) = (&one.offer.user, &one.offer.path);
                match sharing.find_transfer(user, path, asked_at - 5).await {
                    Outcome::Results(transfer) => Some(transfer.id),
                    _ => None,
                }
            }
            (None, None) => None,
        };
        if let Some(transfer) = transfer
            && let Err(error) = sharing.drop_transfer(&one.offer.user, &transfer).await
        {
            tracing::warn!(%error, "could not remove a transfer");
        }
    }

    /// Takes a download that is over off the service's lists, and deletes what
    /// it left in the holding folder.
    async fn clean_up(&self, id: i64) -> Result<(), DbError> {
        let Some(row) = self.db.read(move |c| load(c, id)).await? else {
            return Ok(());
        };
        if let (Some(search), Some(sharing)) = (&row.search, self.providers.sharing.get()) {
            let _ = sharing.drop_search(search).await;
        }
        self.drop_transfer(&row).await;
        let work = self.folders.work();
        for (place, candidate) in row.candidates.iter().enumerate() {
            // Only names that this download gave.
            let ending = candidate.offer.path.rsplit_once('.');
            let ending = ending.map_or("", |(_, ending)| ending).to_lowercase();
            let _ = fs::remove_file(work.join(holding(&format!("{id}-{place}.{ending}"))));
        }
        if let Some(original) = &row.original {
            let held = work.join(original.held(id));
            let _ = fs::remove_file(&held);
            lyrics::remove(&held);
        }
        self.db
            .write(move |tx| {
                tx.execute(
                    "UPDATE download SET search_id = NULL, transfer_id = NULL, asked_at = NULL
                     WHERE id = ?1",
                    [id],
                )
            })
            .await?;
        Ok(())
    }
}

/// Frees the download for another worker, also after a panic, and lets the
/// next one start.
struct Working(Arc<DownloadJob>, i64);

impl Drop for Working {
    fn drop(&mut self) {
        self.0.lock().remove(&self.1);
        self.0.wake.notify_one();
    }
}

struct Song {
    title: String,
    artist: String,
    seconds: Option<f64>,
    aliases: Vec<String>,
}

enum Checked {
    Good {
        quality: Quality,
        /// The fingerprint says that it is the song.
        is_sure: bool,
        reason: String,
    },
    Bad(String),
}

/// Any search shows everything when the user picks, but an upgrade only wants
/// what is better.
fn row_wants_better(c: &Connection, id: i64) -> rusqlite::Result<bool> {
    let sql = "SELECT reason = 'upgrade' FROM download WHERE id = ?1";
    c.query_row(sql, [id], |row| row.get(0))
}

fn attempt(row: &rusqlite::Row<'_>, from: usize) -> rusqlite::Result<Option<Attempt>> {
    let at: Option<i64> = row.get(from)?;
    let (count, file) = (row.get(from + 1)?, row.get(from + 2)?);
    Ok(at.map(|at| Attempt { at, count, file }))
}

/// Doubles the wait until the song is searched for again.
fn wait_longer(
    tx: &Transaction<'_>,
    track: Option<i64>,
    reason: &str,
    existing: Option<i64>,
    now: i64,
) -> rusqlite::Result<()> {
    if reason == "upgrade" {
        let last = tx
            .query_row(
                "SELECT attempt_at, attempt_count, attempt_file_id FROM track WHERE id = ?1",
                [track],
                |row| attempt(row, 0),
            )
            .optional()?
            .flatten();
        let next = retry::next(last, existing, now);
        tx.execute(
            "UPDATE track SET attempt_at = ?2, attempt_count = ?3, attempt_file_id = ?4
             WHERE id = ?1",
            params![track, next.at, next.count, next.file],
        )?;
    } else if reason == "missing" {
        let sql = "SELECT tries FROM wanted WHERE track_id = ?1";
        let tries: Option<u32> = tx.query_row(sql, [track], |row| row.get(0)).optional()?;
        let tries = tries.unwrap_or(0).saturating_add(1);
        let wait = (retry::wait_days(tries, MISSING_WAIT) * 86_400.0) as i64;
        tx.execute(
            "UPDATE wanted SET tries = ?2, next_try_at = ?3 WHERE track_id = ?1",
            params![track, tries, now + wait],
        )?;
    }
    Ok(())
}

async fn blocking<F>(task: F) -> Result<(), Stop>
where
    F: FnOnce() -> Result<(), MoveError> + Send + 'static,
{
    match tokio::task::spawn_blocking(task).await {
        Ok(done) => Ok(done?),
        Err(_) => Err(Stop::Give("The app failed. Its log says why".into())),
    }
}

/// Writes the tags and moves the file to its place in the library.
#[expect(clippy::too_many_arguments, reason = "one caller, which has them all")]
fn bring_in(
    db: &Db,
    folders: &Folders,
    download: i64,
    track: i64,
    held: &str,
    sheet: &Sheet,
    template: &str,
    cover: Option<Cover>,
    extras: &Extras,
    existing: Option<i64>,
    is_import: bool,
    uses_torrents: bool,
) -> Result<(), MoveError> {
    let from = Spot::work(held)?;
    let file = folders.full(&from);
    if !file.is_file() {
        return Err(MoveError::Gone(held.to_owned()));
    }
    // The folder that the album has, and what its files say there.
    let folder::Entry { sheet, stem, .. } =
        folder::enter(db, &folders.music, track, sheet, template, true)?;
    let sheet = &sheet;
    // Writing makes a copy, so a file that is shared with a torrent is only
    // changed if it has to be.
    let stays = uses_torrents
        && extras.is_empty()
        && is_linked(&file)
        && sheet.is_in(&file, cover.is_some());
    let write = if is_import {
        write_own_tags
    } else {
        write_tags
    };
    if !stays && let Err(error) = write(&file, sheet, cover.as_ref()) {
        // It is the right song all the same.
        tracing::warn!(held, error, "could not write the tags");
    }
    if !extras.is_empty()
        && let Err(error) = write_extras(&file, extras)
    {
        tracing::warn!(held, error, "could not write the extra tags");
    }
    let ending = held.rsplit_once('.').map_or("", |(_, ending)| ending);
    let ending = ending.to_lowercase();
    let path = LibraryPath::new(format!("{stem}.{ending}"))?;
    let old_path: Option<String> = db.read_blocking(move |c| {
        let sql = "SELECT path FROM file WHERE id = ?1";
        c.query_row(sql, [existing], |row| row.get(0)).optional()
    })?;
    if let Some(existing) = existing
        && old_path.as_deref() == Some(path.as_str())
    {
        // The new file needs the old one's name. Should the app stop between
        // the two moves, it does the second one when it starts again.
        let reason = replaced(is_import);
        moves::recycle(db, folders, existing, reason, None, Some(&path))?;
    }
    let mut step = Move::new(Kind::Import, from, free_place(folders, &path, &ending)?);
    step.track = Some(track);
    step.download = Some(download);
    moves::carry_out(db, folders, &step)
}

/// The genres of the artist whose album has the song.
fn genres_of(c: &Connection, track: i64) -> rusqlite::Result<Vec<String>> {
    let sql = "SELECT artist.genres FROM track JOIN album ON album.id = album_id
               JOIN artist ON artist.id = artist_id WHERE track.id = ?1";
    let text: Option<String> = c
        .query_row(sql, [track], |row| row.get(0))
        .optional()?
        .flatten();
    Ok(text.map_or_else(Vec::new, |text| catalogue::list(&text)))
}

/// Whether the file has another name somewhere.
fn is_linked(file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|found| found.nlink() > 1)
}

/// Why a file is in the recycle bin.
fn replaced(is_import: bool) -> &'static str {
    if is_import {
        "Replaced by a file from the import folder"
    } else {
        "Replaced by a better file"
    }
}

/// Finds a finished file by its name and exact size. Where the service puts it
/// depends on its version and settings.
fn find_download(folder: &Path, path: &str, size: u64) -> Option<PathBuf> {
    const DEEPEST: usize = 8;
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
    let (stem, ending) = name.rsplit_once('.').unwrap_or((name, ""));
    // Both sides with "_" for whatever some file system does not allow.
    let plain = |text: &str| -> String {
        text.chars()
            .map(|c| if text::is_word(c) { c } else { '_' })
            .collect()
    };
    let (stem, ending) = (plain(stem), ending.to_lowercase());
    let fits = |found: &str| {
        let (found, end) = found.rsplit_once('.').unwrap_or((found, ""));
        let found = plain(found);
        // "name_638123456789.flac" when "name.flac" was taken.
        let rest = found.strip_prefix(stem.as_str());
        end.to_lowercase() == ending
            && rest.is_some_and(|rest| {
                let digits = rest.strip_prefix('_').unwrap_or(rest);
                rest.is_empty() || (digits.len() > 8 && digits.chars().all(|c| c.is_ascii_digit()))
            })
    };
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut folders = vec![(folder.to_owned(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let entry_name = entry.file_name();
            let entry_name = entry_name.to_string_lossy();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < DEEPEST && !entry_name.starts_with('.') {
                    folders.push((entry.path(), depth + 1));
                }
            } else if kind.is_file()
                && fits(&entry_name)
                && let Ok(details) = entry.metadata()
                && details.len() == size
            {
                let at = details.modified().unwrap_or(std::time::UNIX_EPOCH);
                if best.as_ref().is_none_or(|(newest, _)| at > *newest) {
                    best = Some((at, entry.path()));
                }
            }
        }
    }
    best.map(|(_, path)| path)
}

/// A UUID, made of the time and the download's number.
fn search_id(download: i64, count: usize) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos() as u64);
    format!(
        "{:08x}-{:04x}-4{:03x}-8{:03x}-{:012x}",
        (now >> 32) as u32,
        (now >> 16) as u16,
        now & 0xfff,
        count & 0xfff,
        download & 0xffff_ffff_ffff
    )
}

/// Whether a file of this format may have this ending.
fn fits_ending(format: &str, ending: &str) -> bool {
    let ending = ending.to_ascii_lowercase();
    match format {
        "alac" | "aac" => matches!(ending.as_str(), "m4a" | "aac" | "mp4"),
        "ogg" => matches!(ending.as_str(), "ogg" | "oga"),
        "opus" => matches!(ending.as_str(), "opus" | "ogg" | "oga"),
        "aiff" => matches!(ending.as_str(), "aiff" | "aif"),
        format => format == ending,
    }
}

fn capitalised(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + chars.as_str()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_a_finished_file_under_the_names_it_can_get() {
        let root = tempfile::tempdir().unwrap();
        let write = |path: &str, size: usize| {
            let path = root.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, vec![0; size]).unwrap();
            path
        };
        let find = |path: &str, size| find_download(root.path(), path, size);
        write("Album/01 What_.flac", 5);
        let found = write("Album/01 What__638123456789012345.flac", 7);
        write("Album/01 What_ 2.flac", 7);
        write(".vibedigger/holding/01 What_.flac", 7);
        assert_eq!(find(r"x\Album\01 What?.flac", 7), Some(found));
        assert_eq!(find(r"x\Album\01 What?.flac", 6), None);
    }

    #[test]
    fn search_ids_are_uuids() {
        let id = search_id(7, 1);
        let lengths: Vec<usize> = id.split('-').map(str::len).collect();
        assert_eq!(lengths, [8, 4, 4, 4, 12], "{id}");
    }
}
