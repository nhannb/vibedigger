//! Files that the user put into the import folder: which albums they are, and
//! sending them through the same checks as downloads.

use std::cmp::Reverse;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{OptionalExtension, Transaction, params};
use serde::Deserialize;

use super::downloads::{DownloadJob, Refused, insert_import};
use crate::contracts::{Discography, FoundAlbum, Outcome, ProviderError};
use crate::db::{Db, DbError};
use crate::library::incoming::{self, LookError, Match, Plan};
use crate::library::moves::Folders;
use crate::library::scan::unix_now;
use crate::library::tags;
use crate::preferences::Preferences;
use crate::providers::Providers;
use crate::rules::discography::name_key;
use crate::rules::matching::{Heard, assign, closeness, is_likely, sureness};
use crate::rules::verify::similarity;

/// Releases of one provider whose songs are compared with the files.
const COMPARED: usize = 3;
/// Other releases that are offered to the user.
const OFFERED: usize = 10;

pub struct ImportJob {
    db: Db,
    folders: Folders,
    providers: Providers,
    downloads: Arc<DownloadJob>,
    running: AtomicBool,
}

/// What the user ticked: a file, the song they saw next to it, and the library
/// file that they agreed to replace.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct Tick {
    pub file: i64,
    pub song: usize,
    pub replaces: Option<i64>,
}

/// Which pressing is looked for.
struct Wished<'a> {
    /// The catalog number in the files' tags.
    number: Option<&'a str>,
    preferences: &'a Preferences,
}

/// A release and the songs that the files are.
struct Fit {
    songs: Match,
    found: Vec<Option<usize>>,
    /// None when the user said which release it is.
    score: Option<u8>,
}

impl ImportJob {
    pub fn new(db: Db, providers: Providers, downloads: Arc<DownloadJob>) -> Arc<Self> {
        Arc::new(Self {
            db,
            folders: downloads.folders().clone(),
            providers,
            downloads,
            running: AtomicBool::new(false),
        })
    }

    pub fn folders(&self) -> &Folders {
        &self.folders
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    /// Looks through the folder in the background, unless that is going on.
    pub fn start(self: &Arc<Self>) {
        if self.running.swap(true, Ordering::Relaxed) {
            return;
        }
        // Also set back after a panic.
        struct Running(Arc<ImportJob>);
        impl Drop for Running {
            fn drop(&mut self) {
                self.0.running.store(false, Ordering::Relaxed);
            }
        }
        let running = Running(Arc::clone(self));
        tokio::spawn(async move {
            if let Err(error) = running.0.look().await {
                tracing::error!(%error, "could not look through the import folder");
            }
        });
    }

    /// Reads what is new in the folder and proposes a release for each album.
    pub async fn look(&self) -> Result<(), LookError> {
        if self.folders.import_problem().is_some() {
            return Ok(());
        }
        let (db, folder) = (self.db.clone(), self.folders.import.clone());
        let looked = tokio::task::spawn_blocking(move || incoming::look(&db, &folder)).await;
        looked.unwrap_or_else(|error| Err(std::io::Error::other(error).into()))?;
        let new = self.db.read(|c| {
            c.prepare("SELECT id FROM import_album WHERE looked_at IS NULL ORDER BY folder, id")?
                .query_map([], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<i64>>>()
        });
        for album in new.await? {
            self.propose(album).await?;
        }
        Ok(())
    }

    /// Finds the release that the files most likely are. Nothing is proposed if
    /// none fits, and the user can always say something else.
    async fn propose(&self, album: i64) -> Result<(), DbError> {
        let read = self.db.read(move |c| {
            let names = c
                .query_row(
                    "SELECT artist, title FROM import_album WHERE id = ?1",
                    [album],
                    |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?;
            Ok((names, incoming::heard(c, album)?))
        });
        let (Some((artist, title)), files) = read.await? else {
            return Ok(());
        };
        let (ids, files): (Vec<i64>, Vec<Heard>) = files.into_iter().unzip();
        let preferences = self.db.read(Preferences::load).await?;
        let number = self.catalog_number(album).await?;
        let wished = Wished {
            number: number.as_deref(),
            preferences: &preferences,
        };
        // Somebody who knows pressings is asked first if there is one to find,
        // and otherwise when nobody else knows the album.
        let is_pressing = number.is_some()
            || !preferences.preferred_media.is_empty()
            || !preferences.preferred_country.is_empty();
        let (first, last): (&[_], &[_]) = if is_pressing {
            (&self.providers.editions, &self.providers.discographies)
        } else {
            (&self.providers.discographies, &self.providers.editions)
        };
        let (mut others, mut errors) = (Vec::new(), Vec::new());
        let mut best = None;
        for provider in first.iter().chain(last) {
            if files.is_empty() {
                break;
            }
            let answer = best_at(
                provider.as_ref(),
                artist.as_deref(),
                &title,
                &files,
                &wished,
                &mut others,
            )
            .await;
            match answer {
                Ok(Some(fit)) => {
                    best = Some(fit);
                    break;
                }
                Ok(None) => {}
                Err(error) => errors.push(format!("{}: {error}", provider.name())),
            }
        }
        if let Some(best) = &best {
            let id = &best.songs.album.release;
            others.retain(|one: &FoundAlbum| {
                (&one.release.source, &one.release.id) != (&id.source, &id.id)
            });
        }
        others.truncate(OFFERED);
        let others = serde_json::json!(others).to_string();
        // After an outage, the next look tries again.
        let is_done = best.is_some() || errors.is_empty();
        let error = (best.is_none() && !errors.is_empty()).then(|| errors.join("; "));
        self.db
            .write(move |tx| {
                let changed = tx.execute(
                    "UPDATE import_album SET others = ?2, error = ?3, looked_at = ?4
                     WHERE id = ?1 AND is_corrected = 0",
                    params![album, others, error, is_done.then(unix_now)],
                )?;
                if changed > 0 {
                    save(tx, album, best.as_ref(), &ids)?;
                }
                Ok(())
            })
            .await
    }

    /// The catalog number in the tags of the album's first file.
    async fn catalog_number(&self, album: i64) -> Result<Option<String>, DbError> {
        let path = self.db.read(move |c| {
            let sql = "SELECT path FROM import_file
                       WHERE import_album_id = ?1 AND read_error IS NULL ORDER BY path LIMIT 1";
            c.query_row(sql, [album], |row| row.get::<_, String>(0))
                .optional()
        });
        let Some(path) = path.await? else {
            return Ok(None);
        };
        let path = self.folders.import.join(path);
        let read = tokio::task::spawn_blocking(move || tags::read(&path));
        let read = read.await.map_err(|_| DbError::Stopped)?;
        Ok(read.ok().and_then(|(_, tags)| tags.catalog_number))
    }

    /// The user says which release the files are.
    pub async fn choose(
        &self,
        album: i64,
        provider: &dyn Discography,
        release: &str,
    ) -> Result<Result<(), ProviderError>, Refused> {
        let (found, songs) = tokio::join!(provider.release(release), provider.songs(release));
        let (found, songs) = match (found, songs) {
            (Outcome::Results(found), Outcome::Results(songs)) => (found, songs),
            (Outcome::AccessError(error), _) | (_, Outcome::AccessError(error)) => {
                return Ok(Err(error));
            }
            _ => {
                let text = format!("{} does not list the songs of this album", provider.name());
                return Err(Refused::Because(text));
            }
        };
        let songs = Match {
            album: found,
            songs,
            is_mbid: provider.uses_mbids(),
        };
        let saved = self.db.write(move |tx| {
            let changed = tx.execute(
                "UPDATE import_album SET is_corrected = 1, error = NULL, looked_at = ?2,
                     artist_id = NULL, is_new_artist = 0 WHERE id = ?1",
                [album, unix_now()],
            )?;
            let (ids, files): (Vec<i64>, Vec<Heard>) =
                incoming::heard(tx, album)?.into_iter().unzip();
            let found = assign(&files, &songs.songs);
            let fit = Fit {
                songs,
                found,
                score: None,
            };
            save(tx, album, Some(&fit), &ids)?;
            Ok(changed > 0)
        });
        if saved.await? {
            Ok(Ok(()))
        } else {
            Err(Refused::NotFound)
        }
    }

    /// The user says which song a file is, or that it stays out.
    pub async fn set_song(
        &self,
        album: i64,
        file: i64,
        song: Option<usize>,
    ) -> Result<(), Refused> {
        let changed = self.db.write(move |tx| {
            let songs = incoming::release(tx, album)?.map_or(0, |found| found.songs.len());
            if song.is_some_and(|song| song >= songs) {
                return Ok(0);
            }
            // The song is taken from the file that had it.
            tx.execute(
                "UPDATE import_file SET song = NULL WHERE import_album_id = ?1 AND song = ?2",
                params![album, song],
            )?;
            tx.execute(
                "UPDATE import_album SET is_corrected = 1, score = NULL WHERE id = ?1",
                [album],
            )?;
            tx.execute(
                "UPDATE import_file SET song = ?3 WHERE id = ?1 AND import_album_id = ?2",
                params![file, album, song],
            )
        });
        if changed.await? == 0 {
            return Err(Refused::NotFound);
        }
        Ok(())
    }

    /// The user says which artist here it is, or that it is somebody new.
    pub async fn set_artist(&self, album: i64, artist: Option<i64>) -> Result<(), Refused> {
        let changed = self.db.write(move |tx| {
            tx.execute(
                "UPDATE import_album SET artist_id = ?2, is_new_artist = ?2 IS NULL
                 WHERE id = ?1 AND (?2 IS NULL OR EXISTS (SELECT 1 FROM artist WHERE id = ?2))",
                params![album, artist],
            )
        });
        if changed.await? == 0 {
            return Err(Refused::NotFound);
        }
        Ok(())
    }

    /// What an import would do now. It changes nothing.
    pub async fn preview(&self, album: i64) -> Result<Option<(Match, Plan)>, DbError> {
        let folders = self.folders.clone();
        let made = self.db.write(move |tx| {
            let Some(found) = incoming::release(tx, album)? else {
                return Ok(None);
            };
            let nothing = |_: &Plan| Ok(None::<()>);
            let (plan, _) = incoming::plan(tx, &folders, album, &found, nothing)?;
            Ok(Some((found, plan)))
        });
        made.await
    }

    /// Sends the ticked files on their way, if everything is still as the user
    /// saw it. Answers how many those are.
    pub async fn import(
        &self,
        album: i64,
        release: (String, String),
        ticks: Vec<Tick>,
    ) -> Result<usize, Refused> {
        if let Some(problem) = self.folders.import_problem() {
            return Err(Refused::Because(problem));
        }
        let folders = self.folders.clone();
        let started = self.db.write(move |tx| {
            let Some(found) = incoming::release(tx, album)? else {
                return Ok(Err(Refused::NotFound));
            };
            let now = &found.album.release;
            let mut problem = None;
            if (&now.source, &now.id) != (&release.0, &release.1) {
                problem = Some(CHANGED.to_owned());
            }
            let (_, started) = incoming::plan(tx, &folders, album, &found, |plan| {
                problem = problem.take().or(send(tx, plan, &ticks)?);
                Ok(problem.is_none().then_some(ticks.len()))
            })?;
            let text = || problem.unwrap_or_else(|| CHANGED.into());
            Ok(started.ok_or_else(|| Refused::Because(text())))
        });
        let started = started.await??;
        self.downloads.wake();
        Ok(started)
    }
}

const CHANGED: &str = "Something changed since you saw this list. Check it again";

/// Starts the import of the ticked files. Answers why that cannot be, and then
/// whatever it did has to be taken back.
fn send(tx: &Transaction<'_>, plan: &Plan, ticks: &[Tick]) -> rusqlite::Result<Option<String>> {
    if plan.is_undecided {
        return Ok(Some("Say first which artist this is".into()));
    }
    for tick in ticks {
        let step = { plan.files.iter() }.find(|step| step.file == tick.file);
        let Some(step) = step.filter(|step| step.song == tick.song) else {
            return Ok(Some(CHANGED.into()));
        };
        let old = step.existing.as_ref().map(|old| old.id);
        if old != tick.replaces {
            // Never without the user's word for this very file.
            return Ok(Some(match &step.existing {
                Some(old) => format!("The library has {} already", old.path),
                None => CHANGED.into(),
            }));
        }
        if !insert_import(tx, step.track, &step.from, old)? {
            let name = step.path.rsplit('/').next().unwrap_or_default();
            return Ok(Some(format!("{name} is being fetched right now")));
        }
    }
    Ok(None)
}

/// Saves the release of an import album, and which song each of its files is.
fn save(
    tx: &Transaction<'_>,
    album: i64,
    fit: Option<&Fit>,
    files: &[i64],
) -> rusqlite::Result<()> {
    let text = fit.map(|fit| serde_json::json!(fit.songs).to_string());
    tx.execute(
        "UPDATE import_album SET match = ?2, score = ?3 WHERE id = ?1",
        params![album, text, fit.and_then(|fit| fit.score)],
    )?;
    for (at, file) in files.iter().enumerate() {
        let song = fit.and_then(|fit| fit.found.get(at).copied().flatten());
        let sql = "UPDATE import_file SET song = ?2 WHERE id = ?1";
        tx.prepare_cached(sql)?.execute(params![file, song])?;
    }
    Ok(())
}

/// The release at one provider that fits the files best, if one fits. What else
/// was found is added to `others`.
async fn best_at(
    provider: &dyn Discography,
    artist: Option<&str>,
    title: &str,
    files: &[Heard],
    wished: &Wished<'_>,
    others: &mut Vec<FoundAlbum>,
) -> Result<Option<Fit>, ProviderError> {
    let numbered = match wished.number {
        Some(number) => provider.find_catalog_number(number).await,
        None => Outcome::Empty,
    };
    let numbered = match numbered {
        Outcome::Results(found) => found,
        Outcome::Empty => Vec::new(),
        Outcome::AccessError(error) => return Err(error),
    };
    // Other records can have the same number.
    let mut found: Vec<FoundAlbum> = { numbered.into_iter() }
        .filter(|one| similarity(title, &one.release.title) >= 0.8)
        .collect();
    if found.is_empty() {
        found = match provider.search_albums(title, artist).await {
            Outcome::Results(found) => found,
            Outcome::Empty => return Ok(None),
            Outcome::AccessError(error) => return Err(error),
        };
    }
    let likeness = |one: &FoundAlbum| {
        let alike = |a: &str, b: &str| {
            if name_key(a) == name_key(b) {
                100
            } else {
                (similarity(a, b) * 90.0) as i64
            }
        };
        let who = artist.map_or(0, |artist| alike(artist, &one.artist));
        let count = i64::from(one.release.tracks.unwrap_or(0));
        let files = i64::try_from(files.len()).unwrap_or(i64::MAX);
        // Of two editions, the one with as many songs as there are files.
        (
            who + alike(title, &one.release.title),
            wished.preferences.wishes_met(one.edition.as_deref()),
            Reverse((count - files).abs()),
        )
    };
    found.sort_by_cached_key(|one| Reverse(likeness(one)));
    let mut best: Option<(usize, usize, f64, Fit)> = None;
    for (at, one) in found.iter().enumerate().take(COMPARED) {
        let songs = match provider.songs(&one.release.id).await {
            Outcome::Results(songs) => songs,
            Outcome::Empty => continue,
            Outcome::AccessError(error) => return Err(error),
        };
        let fits = assign(files, &songs);
        let (count, close) = (
            fits.iter().flatten().count(),
            closeness(files, &songs, &fits),
        );
        // If they fit equally well, the title decides, and that is the order.
        let is_better = best.as_ref().is_none_or(|(_, most, closest, _)| {
            count > *most || (count == *most && close > *closest + 0.01)
        });
        if is_likely(&fits) && is_better {
            let songs = Match {
                album: one.clone(),
                songs,
                is_mbid: provider.uses_mbids(),
            };
            let fit = Fit {
                songs,
                found: fits,
                score: None,
            };
            best = Some((at, count, close, fit));
        }
    }
    let Some((at, _, close, mut fit)) = best else {
        others.extend(found);
        return Ok(None);
    };
    let chosen = found.remove(at);
    let alike = |a: &str, b: &str| {
        if name_key(a) == name_key(b) {
            1.0
        } else {
            similarity(a, b)
        }
    };
    fit.score = Some(sureness(
        close,
        files.len(),
        alike(title, &chosen.release.title),
        artist.map(|artist| alike(artist, &chosen.artist)),
    ));
    let id = chosen.release.id;
    others.extend(found);
    // A search leaves out details, such as the date.
    match provider.release(&id).await {
        Outcome::Results(whole) => fit.songs.album = whole,
        Outcome::Empty => {}
        Outcome::AccessError(error) => return Err(error),
    }
    Ok(Some(fit))
}
