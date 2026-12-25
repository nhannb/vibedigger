//! Fetching the lyrics of the songs on the list, one after the other.
//!
//! It runs beside the imports, so that no song ever waits for its lyrics.

use std::sync::Arc;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use tokio::time::sleep;

use super::NoticeJob;
use crate::contracts::{LibraryPath, Lyrics, Outcome, ProviderError, Singing};
use crate::db::{Db, DbError};
use crate::library::lyrics;
use crate::library::moves::{Folders, note_change};
use crate::library::scan::unix_now;
use crate::providers::Providers;

const LOOK: Duration = Duration::from_secs(20);
/// After an outage, or when the music folder refuses files.
const REST: Duration = Duration::from_secs(15 * 60);
/// People add lyrics to new songs, so it asks again after this.
const AGAIN: i64 = 30 * 24 * 60 * 60;
const MOST_TRIES: i64 = 4;
/// This many songs in a row without an answer are an outage.
const OUTAGE: u32 = 3;
/// Far more than any song has. The rest is a mistake.
const LONGEST: usize = 200_000;

pub struct LyricsJob {
    db: Db,
    folders: Folders,
    providers: Providers,
    notices: Arc<NoticeJob>,
}

/// The song's files in place.
fn paths(c: &Connection, track: i64) -> rusqlite::Result<Vec<String>> {
    c.prepare_cached("SELECT path FROM file WHERE track_id = ?1 AND missing_since IS NULL")?
        .query_map([track], |row| row.get(0))?
        .collect()
}

enum Trouble {
    /// The services are down, or the folder cannot be written to.
    Rest,
    Database(DbError),
}

impl From<DbError> for Trouble {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

impl LyricsJob {
    pub fn new(
        db: Db,
        folders: Folders,
        providers: Providers,
        notices: Arc<NoticeJob>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            folders,
            providers,
            notices,
        })
    }

    pub async fn run(self: Arc<Self>) {
        loop {
            let wait = match self.work_off().await {
                Ok(true) => LOOK,
                Ok(false) => REST,
                Err(error) => {
                    tracing::error!(%error, "could not look for lyrics");
                    REST
                }
            };
            sleep(wait).await;
        }
    }

    /// Goes through the list. False if it had to stop early.
    pub async fn work_off(&self) -> Result<bool, DbError> {
        let mut failures = 0;
        let started = unix_now();
        while let Some((track, song)) = self.next(started).await? {
            match self.fetch(track, song).await {
                Ok(true) => failures = 0,
                Ok(false) => failures += 1,
                Err(Trouble::Rest) => return Ok(false),
                Err(Trouble::Database(error)) => return Err(error),
            }
            if failures == OUTAGE {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The song that has waited longest. Not one that was tried in this round,
    /// or whose file is just being replaced.
    async fn next(&self, started: i64) -> Result<Option<(i64, Singing)>, DbError> {
        let read = self.db.read(move |c| {
            c.prepare_cached(
                "SELECT track.id, track.title, artist_credit, album.title,
                        coalesce(file.duration_ms, track.duration_ms)
                 FROM lyrics CROSS JOIN track ON track.id = lyrics.track_id
                 JOIN album ON album.id = album_id JOIN file ON file.track_id = track.id
                 WHERE missing_since IS NULL AND read_error IS NULL
                     AND coalesce(file.duration_ms, track.duration_ms) > 0
                     -- As the index has it, so that a long list is not sorted each time.
                     AND lyrics.state IN ('wanted', 'none')
                     AND (lyrics.state = 'wanted' AND coalesce(checked_at, 0) < ?1
                          OR lyrics.state = 'none' AND checked_at < ?1 - ?2 AND tries < ?3)
                     AND NOT EXISTS (SELECT 1 FROM download WHERE track_id = track.id
                                         AND download.state = 'importing')
                 ORDER BY checked_at, lyrics.track_id LIMIT 1",
            )?
            .query_row(params![started, AGAIN, MOST_TRIES], |row| {
                Ok((
                    row.get(0)?,
                    Singing {
                        title: row.get(1)?,
                        artist: row.get(2)?,
                        album: row.get(3)?,
                        duration_ms: row.get::<_, i64>(4)?.unsigned_abs(),
                    },
                ))
            })
            .optional()
        });
        read.await
    }

    /// The song's files that have no lyrics yet.
    async fn bare(&self, track: i64) -> Result<Vec<LibraryPath>, DbError> {
        let paths = self.db.read(move |c| paths(c, track)).await?;
        let music = self.folders.music.clone();
        let look = move || {
            let paths = { paths.iter() }.filter_map(|path| LibraryPath::new(path).ok());
            let is_bare = |path: &LibraryPath| {
                let full = music.join(path.as_str());
                full.is_file() && lyrics::beside(&full).is_empty()
            };
            paths.filter(is_bare).collect()
        };
        let looked = tokio::task::spawn_blocking(look).await;
        looked.map_err(|_| DbError::Stopped)
    }

    /// False if no service had an answer.
    async fn fetch(&self, track: i64, song: Singing) -> Result<bool, Trouble> {
        if self.bare(track).await?.is_empty() {
            self.note(track, Some("found")).await?;
            return Ok(true);
        }
        let mut found = None;
        let mut error = None;
        for source in &self.providers.lyrics {
            match source.lyrics(&song).await {
                Outcome::Results(lyrics) => {
                    found = Some(lyrics);
                    break;
                }
                Outcome::Empty => {}
                Outcome::AccessError(why) => {
                    tracing::warn!(track, error = %why, "{} has no answer", source.name());
                    error = Some(why);
                }
            }
        }
        let (text, is_timed) = match (found, error) {
            (Some(Lyrics::Timed(text)), _) if text.len() <= LONGEST => (text, true),
            (Some(Lyrics::Plain(text)), _) if text.len() <= LONGEST => (text, false),
            (Some(Lyrics::Instrumental), _) => {
                self.note(track, Some("instrumental")).await?;
                return Ok(true);
            }
            (None, Some(error)) => {
                self.note(track, None).await?;
                return match error {
                    ProviderError::BadResponse(_) => Ok(false),
                    _ => Err(Trouble::Rest),
                };
            }
            _ => {
                self.note(track, Some("none")).await?;
                return Ok(true);
            }
        };
        // Asked again: the files can have moved while the service thought.
        let bare = self.bare(track).await?;
        let (music, paths) = (self.folders.music.clone(), bare.clone());
        let write = move || {
            for path in &paths {
                match lyrics::write(&music.join(path.as_str()), &text, is_timed) {
                    Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                        return Err(error);
                    }
                    _ => {}
                }
            }
            Ok(())
        };
        let written = tokio::task::spawn_blocking(write).await;
        if let Err(error) = written.map_err(|_| DbError::Stopped)? {
            tracing::warn!(track, %error, "cannot save lyrics in the music folder");
            self.note(track, None).await?;
            return Err(Trouble::Rest);
        }
        self.note(track, Some("found")).await?;
        let noted = self.db.write(move |tx| {
            let now = unix_now();
            bare.iter().try_for_each(|path| note_change(tx, path, now))
        });
        noted.await?;
        self.notices.tell();
        Ok(true)
    }

    /// Saves what came of it. Without a state, the song waits for the next time.
    async fn note(&self, track: i64, state: Option<&'static str>) -> Result<(), DbError> {
        let saved = self.db.write(move |tx| {
            tx.execute(
                "UPDATE lyrics SET state = coalesce(?2, state), checked_at = ?3,
                     tries = tries + (?2 IS NOT NULL) WHERE track_id = ?1",
                params![track, state, unix_now()],
            )
        });
        saved.await?;
        Ok(())
    }
}
