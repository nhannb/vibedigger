//! Songs from torrents.
//!
//! A torrent usually holds an album, so one serves all of its songs that are
//! being looked for. Each song waits for its own file, which then goes through
//! the same checks as any other download. The torrent keeps its files until it
//! has shared enough, so a file is linked or copied and never moved.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use tokio::sync::{Mutex, Notify};
use tokio::time::{Instant, sleep, timeout};

use crate::contracts::{
    LibraryPath, Outcome, ProviderError, TorrentFile, TorrentOffer, TorrentSource, TorrentState,
};
use crate::db::{Db, DbError};
use crate::library::home;
use crate::library::moves::{self, Folders, holding};
use crate::library::scan::unix_now;
use crate::library::tags;
use crate::preferences::Preferences;
use crate::providers::{Live, Torrents};
use crate::rules::search::Wish;
use crate::rules::torrents::{JudgedTorrent, choose, find_song, judge, query};

/// Torrents tried for one song.
const TRIES: i64 = 3;
/// How long a torrent that was of no use is left out.
const FORGET: i64 = 30 * 24 * 60 * 60;
/// The songs of an album come one after the other, and need one search.
const REMEMBER: Duration = Duration::from_secs(10 * 60);
/// How long the user has to pick from what was shown.
const SHOWN: Duration = Duration::from_secs(60 * 60);
/// Without open torrents there is nothing to look at.
const IDLE: Duration = Duration::from_secs(60 * 60);

/// How long to wait for a torrent. Tests are less patient.
#[derive(Debug, Clone, Copy)]
pub struct TorrentPatience {
    /// Between two looks.
    pub poll: Duration,
    /// Until the program lists what it was given, and until a torrent goes that
    /// nobody needs a file of.
    pub taken: i64,
    /// Until a magnet link knows its files.
    pub files: i64,
    /// Without a new byte.
    pub stalled: i64,
}

impl Default for TorrentPatience {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(10),
            taken: 2 * 60,
            files: 20 * 60,
            stalled: 6 * 60 * 60,
        }
    }
}

/// What came of looking for a torrent.
pub enum Attached {
    /// The song waits for its file.
    Yes,
    /// Why there is none.
    No(String),
    /// The service's name, and what is wrong with it.
    Outage(&'static str, ProviderError),
}

pub struct TorrentJob {
    db: Db,
    folders: Folders,
    torrents: Live<Torrents>,
    patience: TorrentPatience,
    /// What was found for each album. Held while one is chosen, so that an
    /// album's songs find the same one.
    choosing: Mutex<HashMap<i64, Found>>,
    /// What the user was shown for each album, to pick from.
    listed: Mutex<HashMap<i64, Found>>,
    added: Notify,
    /// Wakes the downloads when a file is there, or a torrent was of no use.
    downloads: Arc<Notify>,
}

/// What a pick did.
pub struct Picked {
    /// The songs that now wait for the torrent.
    pub songs: usize,
    /// Songs that are on their way already, and were left as they are.
    pub busy: usize,
}

/// Why there is nothing to search or pick.
pub const NOT_SET_UP: &str =
    "Torrents are not set up. Add Prowlarr and qBittorrent to the settings";

/// Why a torrent cannot be shown or picked.
#[derive(Debug)]
pub enum NotPicked {
    NotFound,
    Because(String),
    Database(DbError),
}

impl From<DbError> for NotPicked {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

/// When it was found, and the offers.
type Found = (Instant, Vec<TorrentOffer>);

struct Row {
    id: i64,
    label: String,
    title: String,
    indexer: String,
    link: String,
    hash: Option<String>,
    state: String,
    is_started: bool,
    done_bytes: i64,
    changed_at: i64,
    finished_at: Option<i64>,
}

/// A song that a torrent was tried for.
struct Song {
    download: i64,
    track: Option<i64>,
    is_waiting: bool,
    path: Option<String>,
}

enum Trouble {
    /// This torrent is of no use.
    Useless(String),
    Outage(ProviderError),
    Database(DbError),
}

impl From<DbError> for Trouble {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

impl From<ProviderError> for Trouble {
    fn from(error: ProviderError) -> Self {
        Self::Outage(error)
    }
}

fn found<T>(outcome: Outcome<T>) -> Result<Option<T>, ProviderError> {
    match outcome {
        Outcome::Results(value) => Ok(Some(value)),
        Outcome::Empty => Ok(None),
        Outcome::AccessError(error) => Err(error),
    }
}

/// The hash in a magnet link.
fn magnet_hash(link: &str) -> Option<String> {
    let (_, rest) = link.split_once("urn:btih:")?;
    let hash = rest.split('&').next()?;
    (hash.len() == 40).then(|| hash.to_lowercase())
}

/// The album that has the song: its id, artist and title.
fn album_of(c: &Connection, track: i64) -> rusqlite::Result<Option<(i64, String, String)>> {
    c.query_row(
        "SELECT album.id, artist.name, album.title FROM track JOIN album ON album.id = album_id
         JOIN artist ON artist.id = artist_id WHERE track.id = ?1",
        [track],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )
    .optional()
}

/// Lets a song wait for a torrent, unless it was cancelled meanwhile.
fn wait_for(tx: &Transaction<'_>, download: i64, torrent: i64, now: i64) -> rusqlite::Result<bool> {
    let changed = tx.execute(
        "UPDATE download SET state = 'transferring', candidates = NULL, place = 0, size = NULL,
             done_bytes = 0, held_path = NULL, error = NULL, updated_at = ?2
         WHERE id = ?1 AND state = 'searching' AND EXISTS (SELECT 1 FROM torrent
             WHERE id = ?3 AND state IN ('adding', 'loading', 'running'))",
        [download, now, torrent],
    )?;
    if changed == 0 {
        return Ok(false);
    }
    tx.execute(
        "INSERT INTO torrent_song (download_id, torrent_id) VALUES (?1, ?2)",
        [download, torrent],
    )?;
    tx.execute(
        "UPDATE torrent SET changed_at = ?2 WHERE id = ?1",
        [torrent, now],
    )?;
    Ok(true)
}

/// Lets the song wait for the torrent that the user picked. False if it is on
/// its way already, and is left as it is.
fn take_over(
    tx: &Transaction<'_>,
    download: i64,
    torrent: i64,
    active: &HashSet<i64>,
) -> rusqlite::Result<bool> {
    let (state, uses_torrents): (String, bool) = tx.query_row(
        "SELECT state, uses_torrents FROM download WHERE id = ?1",
        [download],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let is_free = match state.as_str() {
        // A worker may have just started on it.
        "queued" => !active.contains(&download),
        "searching" | "transferring" => uses_torrents,
        _ => false,
    };
    if !is_free {
        return Ok(false);
    }
    let is_there: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM torrent_song
             WHERE download_id = ?1 AND torrent_id = ?2 AND state = 'waiting')",
        [download, torrent],
        |row| row.get(0),
    )?;
    if is_there && state == "transferring" {
        tx.execute(
            "UPDATE download SET is_picked = 1 WHERE id = ?1",
            [download],
        )?;
        return Ok(true);
    }
    tx.execute(
        "DELETE FROM torrent_song WHERE download_id = ?1 AND torrent_id = ?2",
        [download, torrent],
    )?;
    tx.execute(
        "UPDATE torrent_song SET state = 'failed' WHERE download_id = ?1",
        [download],
    )?;
    tx.execute(
        "UPDATE download SET state = 'searching', uses_torrents = 1, is_picked = 1 WHERE id = ?1",
        [download],
    )?;
    wait_for(tx, download, torrent, unix_now())
}

/// Sends a song back to look for another torrent.
fn give_back(tx: &Transaction<'_>, download: i64, torrent: i64, why: &str) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE torrent_song SET state = 'failed' WHERE download_id = ?1 AND torrent_id = ?2",
        [download, torrent],
    )?;
    tx.execute(
        "UPDATE download SET state = 'searching', error = ?2, updated_at = ?3
         WHERE id = ?1 AND state = 'transferring'",
        params![download, why, unix_now()],
    )?;
    Ok(())
}

impl TorrentJob {
    pub fn new(
        db: Db,
        folders: Folders,
        torrents: Live<Torrents>,
        patience: TorrentPatience,
        downloads: Arc<Notify>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            folders,
            torrents,
            patience,
            choosing: Mutex::default(),
            listed: Mutex::default(),
            added: Notify::new(),
            downloads,
        })
    }

    pub async fn run(self: Arc<Self>) {
        loop {
            if let Err(error) = self.look().await {
                tracing::error!(%error, "could not look after the torrents");
            }
            let open = self.db.read(|c| {
                let sql = "SELECT EXISTS (SELECT 1 FROM torrent WHERE state != 'gone')";
                c.query_row(sql, [], |row| row.get(0))
            });
            let wait = if open.await.unwrap_or(true) {
                self.patience.poll
            } else {
                IDLE
            };
            let _ = timeout(wait, self.added.notified()).await;
        }
    }

    /// Drops what an earlier search service found.
    pub async fn forget_searches(&self) {
        self.choosing.lock().await.clear();
        self.listed.lock().await.clear();
        self.added.notify_one();
    }

    /// Every torrent that a search for the album finds, for the user to pick.
    pub async fn browse(&self, album: i64) -> Result<Vec<JudgedTorrent>, NotPicked> {
        let read = self.db.read(move |c| {
            let names = c
                .query_row(
                    "SELECT artist.name, album.title FROM album
                     JOIN artist ON artist.id = artist_id WHERE album.id = ?1",
                    [album],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .optional()?;
            Ok((names, Preferences::load(c)?.targets))
        });
        let (Some((artist, title)), targets) = read.await? else {
            return Err(NotPicked::NotFound);
        };
        let Some(torrents) = self.torrents.get() else {
            return Err(NotPicked::Because(NOT_SET_UP.into()));
        };
        let search = &torrents.search;
        let offers = match search.search(&query(&artist, &title)).await {
            Outcome::Results(offers) => offers,
            Outcome::Empty => Vec::new(),
            Outcome::AccessError(error) => {
                return Err(NotPicked::Because(format!("{}: {error}", search.name())));
            }
        };
        let mut listed = self.listed.lock().await;
        listed.retain(|_, (at, _)| at.elapsed() < SHOWN);
        listed.insert(album, (Instant::now(), offers.clone()));
        Ok(judge(&artist, &title, offers, &targets))
    }

    /// Gets the album's missing songs from the torrent that the user picked.
    /// `active` are the downloads that a worker has in hand.
    pub async fn pick(
        &self,
        album: i64,
        offer: &str,
        active: HashSet<i64>,
    ) -> Result<Picked, NotPicked> {
        let offer = {
            let listed = self.listed.lock().await;
            let found = listed.get(&album);
            found.and_then(|(_, offers)| offers.iter().find(|one| one.id == offer).cloned())
        };
        let Some(offer) = offer else {
            return Err(NotPicked::Because("The list is old. Search again".into()));
        };
        // Held so that no song chooses a torrent meanwhile.
        let _choosing = self.choosing.lock().await;
        let id = offer.id.clone();
        let open = self.db.read(move |c| {
            c.query_row(
                "SELECT id FROM torrent WHERE album_id = ?1 AND offer_id = ?2
                     AND state IN ('adding', 'loading', 'running')",
                params![album, id],
                |row| row.get::<_, i64>(0),
            )
            .optional()
        });
        let open = open.await?;
        if let (None, Some(hash)) = (open, &offer.hash) {
            let Some(torrents) = self.torrents.get() else {
                return Err(NotPicked::Because(NOT_SET_UP.into()));
            };
            let client = &torrents.client;
            let name = client.name();
            match client.knows(hash).await {
                Ok(false) => {}
                Ok(true) => {
                    let text = format!("{name} has this torrent already");
                    return Err(NotPicked::Because(text));
                }
                Err(error) => return Err(NotPicked::Because(format!("{name}: {error}"))),
            }
        }
        let write = self.db.write(move |tx| {
            let songs = home::songs_to_complete(tx, album)?;
            home::want(tx, &songs, unix_now())?;
            let mut picked = Picked { songs: 0, busy: 0 };
            let mut torrent = open;
            for track in songs {
                let Some((download, _)) =
                    super::downloads::insert(tx, track, "missing", false, None)?
                else {
                    continue;
                };
                let id = match torrent {
                    Some(id) => id,
                    None => {
                        let now = unix_now();
                        let id = tx.query_row(
                            "INSERT INTO torrent (album_id, label, offer_id, title, indexer, link,
                                                  hash, state, changed_at, created_at)
                             VALUES (?1, 'vibedigger-' || ?2 || '-' || ?3, ?4, ?5, ?6, ?7, ?8,
                                     'adding', ?2, ?2)
                             RETURNING id",
                            params![
                                album,
                                now,
                                download,
                                offer.id,
                                offer.title,
                                offer.indexer,
                                offer.link,
                                offer.hash
                            ],
                            |row| row.get(0),
                        )?;
                        torrent = Some(id);
                        id
                    }
                };
                if take_over(tx, download, id, &active)? {
                    picked.songs += 1;
                } else {
                    picked.busy += 1;
                }
            }
            // Nothing needs it after all.
            if open.is_none() && picked.songs == 0 {
                tx.execute("DELETE FROM torrent WHERE id = ?1", [torrent])?;
            }
            Ok(picked)
        });
        let picked = write.await?;
        self.added.notify_one();
        Ok(picked)
    }

    /// Finds a torrent for a song, or one that is there already.
    pub async fn attach(&self, download: i64, track: i64) -> Result<Attached, DbError> {
        let mut recent = self.choosing.lock().await;
        let Some(torrents) = self.torrents.get() else {
            return Ok(Attached::No("Torrents are not set up".into()));
        };
        let read = self.db.read(move |c| {
            let Some(album) = album_of(c, track)? else {
                return Ok(None);
            };
            let tried: i64 = c.query_row(
                "SELECT count(*) FROM torrent_song WHERE download_id = ?1",
                [download],
                |row| row.get(0),
            )?;
            let open: Option<i64> = c
                .query_row(
                    "SELECT id FROM torrent WHERE album_id = ?1
                         AND state IN ('adding', 'loading', 'running')
                         AND id NOT IN (SELECT torrent_id FROM torrent_song WHERE download_id = ?2)
                         AND NOT EXISTS (SELECT 1 FROM torrent_song JOIN download
                             ON download.id = download_id
                             WHERE torrent_id = torrent.id AND track_id = ?3
                                 AND download.state IN ('failed', 'quarantined'))
                     ORDER BY id DESC LIMIT 1",
                    [album.0, download, track],
                    |row| row.get(0),
                )
                .optional()?;
            let useless: Vec<String> = c
                .prepare_cached(
                    "SELECT offer_id FROM torrent WHERE album_id = ?1 AND (
                         id IN (SELECT torrent_id FROM torrent_song WHERE download_id = ?2)
                         OR created_at > ?3 AND (error IS NOT NULL
                             -- Its file of this song was bad before.
                             OR EXISTS (SELECT 1 FROM torrent_song JOIN download
                                 ON download.id = download_id
                                 WHERE torrent_id = torrent.id AND track_id = ?4
                                     AND download.state IN ('failed', 'quarantined'))))",
                )?
                .query_map([album.0, download, unix_now() - FORGET, track], |row| {
                    row.get(0)
                })?
                .collect::<rusqlite::Result<_>>()?;
            let targets = Preferences::load(c)?.targets;
            Ok(Some((album, tried, open, useless, targets)))
        });
        let Some((album, tried, open, useless, targets)) = read.await? else {
            return Ok(Attached::No("The song is no longer listed".into()));
        };
        if tried >= TRIES {
            return Ok(Attached::No("None of the torrents had a good file".into()));
        }
        if let Some(torrent) = open {
            // If it goes at this moment, the song is looked for once more.
            self.db
                .write(move |tx| wait_for(tx, download, torrent, unix_now()))
                .await?;
            self.added.notify_one();
            return Ok(Attached::Yes);
        }
        let (album_id, artist, title) = album;
        let search = &torrents.search;
        recent.retain(|_, (at, _)| at.elapsed() < REMEMBER);
        let offers = if let Some((_, offers)) = recent.get(&album_id) {
            offers.clone()
        } else {
            let offers = match search.search(&query(&artist, &title)).await {
                Outcome::Results(offers) => offers,
                Outcome::Empty => Vec::new(),
                Outcome::AccessError(error) => return Ok(Attached::Outage(search.name(), error)),
            };
            let offers = choose(&artist, &title, offers, &targets);
            recent.insert(album_id, (Instant::now(), offers.clone()));
            offers
        };
        for offer in offers {
            if useless.contains(&offer.id) {
                continue;
            }
            if let Some(hash) = &offer.hash {
                match torrents.client.knows(hash).await {
                    // It is the user's own, or of another program.
                    Ok(true) => continue,
                    Ok(false) => {}
                    Err(error) => {
                        return Ok(Attached::Outage(torrents.client.name(), error));
                    }
                }
            }
            tracing::info!(download, title = offer.title, "chose a torrent");
            let insert = self.db.write(move |tx| {
                let now = unix_now();
                let torrent: i64 = tx.query_row(
                    "INSERT INTO torrent (album_id, label, offer_id, title, indexer, link, hash,
                                          state, changed_at, created_at)
                     VALUES (?1, 'vibedigger-' || ?2 || '-' || ?3, ?4, ?5, ?6, ?7, ?8, 'adding',
                             ?2, ?2)
                     RETURNING id",
                    params![
                        album_id,
                        now,
                        download,
                        offer.id,
                        offer.title,
                        offer.indexer,
                        offer.link,
                        offer.hash
                    ],
                    |row| row.get(0),
                )?;
                if !wait_for(tx, download, torrent, now)? {
                    tx.execute("DELETE FROM torrent WHERE id = ?1", [torrent])?;
                }
                Ok(())
            });
            insert.await?;
            self.added.notify_one();
            return Ok(Attached::Yes);
        }
        Ok(Attached::No(
            "Nobody shares it, and no torrent has it".into(),
        ))
    }

    /// Looks at each open torrent once.
    pub async fn look(&self) -> Result<(), DbError> {
        let open: Vec<i64> = self
            .db
            .read(|c| {
                c.prepare("SELECT id FROM torrent WHERE state != 'gone' ORDER BY id")?
                    .query_map([], |row| row.get(0))?
                    .collect()
            })
            .await?;
        for id in open {
            let Some(torrents) = self.torrents.get() else {
                self.show(id, "Torrents are not set up".into()).await?;
                continue;
            };
            // As long as it gets on.
            loop {
                match self.step(id, &torrents).await {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(Trouble::Useless(reason)) => self.give_up(id, reason).await?,
                    Err(Trouble::Outage(error)) => {
                        tracing::warn!(id, %error, "a torrent has to wait");
                        self.show(id, error.to_string()).await?;
                        break;
                    }
                    Err(Trouble::Database(error)) => return Err(error),
                }
            }
        }
        Ok(())
    }

    /// The torrent, and its songs. A song whose download is over does not wait.
    async fn load(&self, id: i64) -> Result<(Row, Vec<Song>), DbError> {
        let load = self.db.write(move |tx| {
            tx.execute(
                "UPDATE torrent_song SET state = 'failed'
                 WHERE torrent_id = ?1 AND state = 'waiting' AND NOT EXISTS
                     (SELECT 1 FROM download WHERE id = download_id AND state = 'transferring')",
                [id],
            )?;
            let row = tx.query_row(
                "SELECT id, label, title, indexer, link, hash, state, is_started, done_bytes,
                        changed_at, finished_at FROM torrent WHERE id = ?1",
                [id],
                |row| {
                    Ok(Row {
                        id: row.get(0)?,
                        label: row.get(1)?,
                        title: row.get(2)?,
                        indexer: row.get(3)?,
                        link: row.get(4)?,
                        hash: row.get(5)?,
                        state: row.get(6)?,
                        is_started: row.get(7)?,
                        done_bytes: row.get(8)?,
                        changed_at: row.get(9)?,
                        finished_at: row.get(10)?,
                    })
                },
            )?;
            let songs = {
                tx.prepare_cached(
                    "SELECT download_id, track_id, torrent_song.state = 'waiting', path
                 FROM torrent_song JOIN download ON download.id = download_id
                 WHERE torrent_id = ?1 AND torrent_song.state != 'failed' ORDER BY download_id",
                )?
            }
            .query_map([id], |row| {
                Ok(Song {
                    download: row.get(0)?,
                    track: row.get(1)?,
                    is_waiting: row.get(2)?,
                    path: row.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
            Ok((row, songs))
        });
        load.await
    }

    async fn set_state(&self, id: i64, state: &'static str) -> Result<(), DbError> {
        let set = self.db.write(move |tx| {
            tx.execute(
                "UPDATE torrent SET state = ?2, changed_at = ?3 WHERE id = ?1",
                params![id, state, unix_now()],
            )
        });
        set.await.map(|_| ())
    }

    /// Shows at each waiting song why nothing happens.
    async fn show(&self, id: i64, text: String) -> Result<(), DbError> {
        let show = self.db.write(move |tx| {
            tx.execute(
                "UPDATE download SET error = ?2 WHERE state = 'transferring' AND id IN
                     (SELECT download_id FROM torrent_song
                      WHERE torrent_id = ?1 AND state = 'waiting')",
                params![id, text],
            )
        });
        show.await.map(|_| ())
    }

    /// Lets the songs look for another torrent, and removes this one.
    async fn give_up(&self, id: i64, reason: String) -> Result<(), DbError> {
        tracing::info!(id, reason, "a torrent is of no use");
        let leave = self.db.write(move |tx| {
            let waiting: Vec<i64> = {
                tx.prepare(
                "SELECT download_id FROM torrent_song WHERE torrent_id = ?1 AND state = 'waiting'",
            )?
            }
            .query_map([id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
            for download in waiting {
                give_back(tx, download, id, &reason)?;
            }
            tx.execute(
                "UPDATE torrent SET state = 'leaving', error = ?2, changed_at = ?3 WHERE id = ?1",
                params![id, reason, unix_now()],
            )
        });
        leave.await?;
        self.downloads.notify_one();
        Ok(())
    }

    /// Does the next thing for a torrent. True if there is more to do at once.
    async fn step(&self, id: i64, torrents: &Torrents) -> Result<bool, Trouble> {
        let (row, songs) = self.load(id).await?;
        let is_wanted = songs.iter().any(|song| song.is_waiting);
        match row.state.as_str() {
            "adding" | "loading" if !is_wanted => {
                self.set_state(id, "leaving").await?;
                Ok(true)
            }
            "adding" => self.add(&row, torrents).await,
            "loading" => self.load_files(&row, torrents).await,
            "running" => {
                let preferences = self.db.read(Preferences::load).await?;
                let is_kept = preferences.seed_ratio.is_none() && preferences.seed_hours.is_none();
                // Nothing can happen to it, so the program is left in peace.
                if is_kept && !is_wanted && row.finished_at.is_some() {
                    return Ok(false);
                }
                self.follow(&row, songs, &preferences, torrents).await
            }
            // Asked for just when it had to go.
            "leaving" if is_wanted => Err(Trouble::Useless("The torrent was removed".into())),
            "leaving" => {
                let client = &torrents.client;
                if let Some(torrent) = found(client.find(&row.label).await)? {
                    client.remove(&row.label).await?;
                    self.remove_folder(&row.label, torrent.folders).await;
                }
                self.set_state(id, "gone").await?;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    /// Removes the empty folder that some versions leave behind. It takes them
    /// a moment to remove the files.
    async fn remove_folder(&self, label: &str, folders: Vec<PathBuf>) {
        for folder in folders.iter().filter(|folder| folder.ends_with(label)) {
            for _ in 0..5 {
                match fs::remove_dir(folder) {
                    Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {
                        sleep(self.patience.poll.min(Duration::from_secs(1))).await;
                    }
                    _ => break,
                }
            }
        }
    }

    async fn add(&self, row: &Row, torrents: &Torrents) -> Result<bool, Trouble> {
        let client = &torrents.client;
        // A crash can come between adding it and saving so.
        if found(client.find(&row.label).await)?.is_none() {
            let useless = |error| match error {
                ProviderError::BadResponse(reason) => Trouble::Useless(reason),
                error => Trouble::Outage(error),
            };
            let source = found(torrents.search.fetch(&row.link).await).map_err(useless)?;
            let Some(source) = source else {
                return Err(Trouble::Useless("The torrent is no longer listed".into()));
            };
            let hash = match &source {
                TorrentSource::Magnet(link) => magnet_hash(link),
                TorrentSource::File(_) => None,
            };
            if let Some(hash) = hash.as_ref().or(row.hash.as_ref())
                && client.knows(hash).await?
            {
                let name = client.name();
                let reason = format!("{name} has this torrent already, and it is not ours");
                return Err(Trouble::Useless(reason));
            }
            client.add(&source, &row.label).await.map_err(useless)?;
        }
        self.set_state(row.id, "loading").await?;
        Ok(true)
    }

    /// Waits until the files are known.
    async fn load_files(&self, row: &Row, torrents: &Torrents) -> Result<bool, Trouble> {
        let client = &torrents.client;
        let waited = unix_now() - row.changed_at;
        let Some(torrent) = found(client.find(&row.label).await)? else {
            return if waited > self.patience.taken {
                let text = "It was not taken. Maybe the same torrent is there already";
                Err(Trouble::Useless(text.into()))
            } else {
                Ok(false)
            };
        };
        if let TorrentState::Failed(reason) = torrent.state {
            return Err(Trouble::Useless(reason));
        }
        if found(client.files(&row.label).await)?.is_some() {
            self.set_state(row.id, "running").await?;
            return Ok(true);
        }
        if waited > self.patience.files {
            let text = "Nobody could say which files the torrent has";
            return Err(Trouble::Useless(text.into()));
        }
        Ok(false)
    }

    async fn follow(
        &self,
        row: &Row,
        mut songs: Vec<Song>,
        preferences: &Preferences,
        torrents: &Torrents,
    ) -> Result<bool, Trouble> {
        let client = &torrents.client;
        let Some(torrent) = found(client.find(&row.label).await)? else {
            let reason = format!("The torrent was removed in {}", client.name());
            return Err(Trouble::Useless(reason));
        };
        if let TorrentState::Failed(reason) = torrent.state {
            return Err(Trouble::Useless(reason));
        }
        let Some(files) = found(client.files(&row.label).await)? else {
            return Ok(false);
        };

        for song in songs.iter_mut().filter(|song| song.path.is_none()) {
            self.name_file(row, song, &files).await?;
        }
        songs.retain(|song| song.path.is_some());
        if songs.is_empty() {
            // It can still have the album's other songs, which may be looked for
            // elsewhere at the moment. So it stays for a while, and is not blamed.
            if row.is_started || unix_now() - row.changed_at >= self.patience.taken {
                self.set_state(row.id, "leaving").await?;
                return Ok(true);
            }
            return Ok(false);
        }

        let is_chosen = |file: &TorrentFile| {
            (preferences.whole_albums && !preferences.too_large(file.size, "", None))
                || songs
                    .iter()
                    .any(|song| song.path.as_ref() == Some(&file.path))
        };
        let places = |is_wanted: bool| -> Vec<usize> {
            let files = files.iter();
            let wrong = files.filter(|f| is_chosen(f) == is_wanted && f.is_wanted != is_wanted);
            wrong.map(|file| file.place).collect()
        };
        let (more, fewer) = (places(true), places(false));
        // First these, so that it never loads what nobody asked for.
        client.choose(&row.label, &fewer, false).await?;
        client.choose(&row.label, &more, true).await?;
        if !row.is_started || !more.is_empty() {
            client.start(&row.label).await?;
            let id = row.id;
            let sql = "UPDATE torrent SET is_started = 1 WHERE id = ?1";
            self.db.write(move |tx| tx.execute(sql, [id])).await?;
        }

        let mut is_waiting = false;
        for song in songs.iter().filter(|song| song.is_waiting) {
            let file = files
                .iter()
                .find(|file| Some(&file.path) == song.path.as_ref());
            let Some(file) = file else {
                return Err(Trouble::Useless("The torrent's files changed".into()));
            };
            let is_there = file.done == file.size
                && torrent.state != TorrentState::Preparing
                && self.take(row, song, file, &torrent.folders).await?;
            is_waiting |= !is_there;
        }
        self.keep_time(row, &files, is_waiting, torrent.ratio, preferences)
            .await
    }

    /// Finds the song's file in the torrent.
    async fn name_file(
        &self,
        row: &Row,
        song: &mut Song,
        files: &[TorrentFile],
    ) -> Result<(), DbError> {
        let (download, track, torrent) = (song.download, song.track, row.id);
        let read = self.db.read(move |c| {
            let wish = track.map(|track| super::downloads::wish(c, download, track, None));
            Ok((wish.transpose()?.flatten(), Preferences::load(c)?))
        });
        let (wish, preferences): (Option<Wish>, _) = read.await?;
        let audio: Vec<TorrentFile> = { files.iter() }
            .filter(|file| tags::is_audio(&file.path) && LibraryPath::new(&file.path).is_ok())
            .cloned()
            .collect();
        let found = wish.and_then(|wish| {
            find_song(
                &wish,
                &row.title,
                &row.indexer,
                &audio,
                &preferences.targets,
            )
            .filter(|(_, item)| {
                !preferences.too_large(
                    item.offer.size,
                    &item.offer.quality.format,
                    wish.seconds.or(item.offer.seconds),
                )
            })
        });
        let Some((place, judged)) = found else {
            let refuse = self
                .db
                .write(move |tx| give_back(tx, download, torrent, "The torrent does not have it"));
            refuse.await?;
            self.downloads.notify_one();
            return Ok(());
        };
        let path = { files.iter() }.find(|file| file.place == place);
        song.path = path.map(|file| file.path.clone());
        let path = song.path.clone();
        self.db
            .write(move |tx| {
                tx.execute(
                    "UPDATE torrent_song SET path = ?3 WHERE download_id = ?1 AND torrent_id = ?2",
                    params![download, torrent, path],
                )?;
                tx.execute(
                    "UPDATE download SET candidates = ?2, place = 0, size = ?3 WHERE id = ?1",
                    params![
                        download,
                        serde_json::json!([judged]).to_string(),
                        judged.offer.size
                    ],
                )
            })
            .await?;
        Ok(())
    }

    /// Hands a finished file to the checks. False if it is not in place yet.
    async fn take(
        &self,
        row: &Row,
        song: &Song,
        file: &TorrentFile,
        places: &[PathBuf],
    ) -> Result<bool, DbError> {
        let ending = file.path.rsplit_once('.').map_or("", |(_, ending)| ending);
        let held = holding(&format!("{}-0.{}", song.download, ending.to_lowercase()));
        let to = self.folders.work().join(&held);
        let from: Vec<PathBuf> = places.iter().map(|place| place.join(&file.path)).collect();
        let (size, links) = (file.size, self.db.read(Preferences::load).await?.links);
        let bring = move || {
            let has_size = |path: &&PathBuf| fs::metadata(path).is_ok_and(|now| now.len() == size);
            let from = { from.iter() }
                .find(has_size)
                .ok_or(io::ErrorKind::NotFound)?;
            link_or_copy(from, &to, links)
        };
        let brought = tokio::task::spawn_blocking(bring).await;
        if let Err(error) = brought.map_err(|_| DbError::Stopped)? {
            let text = if error.kind() == io::ErrorKind::NotFound {
                let folder = places.first().map(|place| place.display().to_string());
                let folder = folder.unwrap_or_default();
                format!("The torrent has the file, but vibedigger does not see it in {folder}")
            } else {
                format!("Cannot copy the file from the torrent: {error}")
            };
            self.show(row.id, text).await?;
            return Ok(false);
        }
        let (download, torrent) = (song.download, row.id);
        self.db
            .write(move |tx| {
                tx.execute(
                    "UPDATE torrent_song SET state = 'taken'
                     WHERE download_id = ?1 AND torrent_id = ?2",
                    [download, torrent],
                )?;
                tx.execute(
                    "UPDATE download SET state = 'checking', held_path = ?2, done_bytes = size,
                         error = NULL, updated_at = ?3
                     WHERE id = ?1 AND state = 'transferring'",
                    params![download, held, unix_now()],
                )
            })
            .await?;
        self.downloads.notify_one();
        Ok(true)
    }

    /// Notes how far it is, and lets it go when it is dead or has shared enough.
    async fn keep_time(
        &self,
        row: &Row,
        files: &[TorrentFile],
        is_waiting: bool,
        ratio: f64,
        preferences: &Preferences,
    ) -> Result<bool, Trouble> {
        let now = unix_now();
        let done: u64 = files.iter().map(|file| file.done).sum();
        let done = i64::try_from(done).unwrap_or(i64::MAX);
        let (id, is_new) = (row.id, done != row.done_bytes);
        if is_waiting && !is_new && now - row.changed_at > self.patience.stalled {
            return Err(Trouble::Useless("Nobody sends the torrent".into()));
        }
        // Of a whole album the other files count too, until they stop coming.
        let is_stalled = !is_new && now - row.changed_at > self.patience.stalled;
        let is_loading = preferences.whole_albums
            && !is_stalled
            && files
                .iter()
                .any(|file| file.done < file.size && !preferences.too_large(file.size, "", None));
        let finished_at = (!is_waiting && !is_loading).then_some(row.finished_at.unwrap_or(now));
        let progress: Vec<(String, u64)> = { files.iter() }
            .filter(|file| is_new && file.done > 0)
            .map(|file| (file.path.clone(), file.done))
            .collect();
        let is_over = finished_at.is_some_and(|finished| {
            let has_shared = preferences.seed_ratio.is_some_and(|most| ratio >= most);
            let is_old = preferences
                .seed_hours
                .is_some_and(|hours| now - finished >= i64::from(hours) * 60 * 60);
            has_shared || is_old
        });
        let save = self.db.write(move |tx| {
            tx.execute(
                "UPDATE torrent SET done_bytes = ?2,
                     finished_at = iif(?3 IS NULL, NULL, coalesce(finished_at, ?3)),
                     changed_at = iif(done_bytes = ?2, changed_at, ?4),
                     state = iif(?5, 'leaving', state) WHERE id = ?1",
                params![id, done, finished_at, now, is_over],
            )?;
            let mut show = tx.prepare_cached(
                "UPDATE download SET done_bytes = ?3, error = NULL
                 WHERE state = 'transferring' AND id IN (SELECT download_id FROM torrent_song
                     WHERE torrent_id = ?1 AND path = ?2 AND state = 'waiting')",
            )?;
            for (path, done) in progress {
                show.execute(params![id, path, done])?;
            }
            Ok(())
        });
        save.await?;
        Ok(is_over)
    }
}

/// Gives the file a second name, or else copies it. Whoever changes it later
/// puts a new file in its place, so the torrent's own never changes.
fn link_or_copy(from: &Path, to: &Path, links: bool) -> io::Result<()> {
    if let Some(folder) = to.parent() {
        fs::create_dir_all(folder)?;
    }
    // What a crash left halfway.
    let _ = fs::remove_file(to);
    // The file can be a link itself, whose target would then be shared.
    let is_plain = fs::symlink_metadata(from)?.is_file();
    if links && is_plain && fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    moves::copy_checked(from, to)
}
