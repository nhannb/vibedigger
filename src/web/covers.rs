//! Album covers: the pictures beside and inside the music files, and the ones
//! online. A copy of each picture from a service is kept, so that it is
//! fetched once and not again on every visit.

use std::borrow::Borrow;
use std::collections::HashMap;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read, Seek};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, SystemTime};

use axum::body::{Body, Bytes};
use axum::extract::{Path as Id, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lofty::config::ParseOptions;
use lofty::file::TaggedFileExt;
use lofty::picture::PictureType;
use lofty::probe::Probe;
use rusqlite::Connection;
use serde::Deserialize;
use tokio::sync::{Mutex as AsyncMutex, Notify, OwnedSemaphorePermit, Semaphore, TryAcquireError};
use tokio::time::{Instant, sleep_until};
use tower_http::services::ServeFile;

use super::{App, Failure};
use crate::contracts::{LibraryPath, Outcome, Pictures, ProviderError};
use crate::rules::matching::disc_folder;

/// Room for about ten thousand small covers.
const MOST_BYTES: u64 = 200 * 1024 * 1024;
/// A small cover is far under this. A larger file is served but not kept.
const LARGEST_KEPT: usize = 1024 * 1024;
/// A file takes a block of the disk, even an empty one.
const BLOCK: u64 = 4096;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// A request that failed is not repeated for this long.
const AFTER_A_FAILURE: Duration = Duration::from_secs(5 * 60);
/// A service that cannot be reached is left alone for this long.
const LEFT_ALONE: Duration = Duration::from_secs(60);
/// A file name must be shorter than 256 bytes.
const LONGEST_NAME: usize = 200;
/// So many pictures are held in memory at once, from any source. One that is
/// on the disk is sent piece by piece and counts for nothing.
const BODIES: usize = 4;
/// Reading a file takes this many, because its tags are in memory beside the
/// picture.
const PER_READING: u32 = 2;
/// How many of them may wait for a service, so that a slow one does not hold up
/// the pictures inside the files.
const FETCHES: usize = 2;
/// A larger picture from a service is dropped.
const LARGEST_FETCHED: usize = 5 * 1024 * 1024;
/// A picture that nobody has taken a piece of for this long is given up.
const STALLED: Duration = Duration::from_secs(30);
/// Of a picture in memory, sent at once.
const PIECE: usize = 16 * 1024;
/// The folder is measured again after this many new files.
const PRUNE_EVERY: usize = 100;
/// A larger picture inside a song file is not a cover that a page needs.
const LARGEST_EMBEDDED: usize = 5 * 1024 * 1024;
/// Song files without a picture are not read again for this long, unless one
/// of them changes.
const NO_PICTURE_FOR: Duration = Duration::from_secs(60 * 60);
/// The picture files of an album folder, the preferred first.
const PICTURE_FILES: [&str; 4] = ["cover.jpg", "cover.png", "folder.jpg", "folder.png"];
/// For an album's own cover, which can change.
const AN_HOUR: &str = "private, max-age=3600";
/// For the picture behind one address.
const FOR_GOOD: &str = "private, max-age=31536000, immutable";

pub struct Covers {
    folder: PathBuf,
    pictures: Arc<dyn Pictures>,
    bodies: Arc<Semaphore>,
    fetches: Arc<Semaphore>,
    /// Reading the pictures inside a file takes the memory for all of them, so
    /// one file is read at a time.
    reading: Arc<Semaphore>,
    /// Tells the one reader that waits that places were given back.
    freed: Arc<Notify>,
    /// So that two requests for one cover fetch it once.
    fetching: Mutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>,
    /// The sets of song files that hold no picture, and until when to believe it.
    bare: Mutex<HashMap<u64, Instant>>,
    /// The addresses whose request failed, and until when not to repeat it.
    failed: Mutex<HashMap<PathBuf, Instant>>,
    /// The same for the hosts that could not be reached.
    down: Mutex<HashMap<String, Instant>>,
    stored: AtomicUsize,
}

/// The places that a picture in memory takes, until it is dropped.
struct Slot {
    body: Option<OwnedSemaphorePermit>,
    _fetch: Option<OwnedSemaphorePermit>,
    freed: Arc<Notify>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        // Free before the waiting reader is told.
        self.body = None;
        self.freed.notify_one();
    }
}

/// A picture, with its type.
enum Picture {
    /// Sent from the disk.
    File(PathBuf, &'static str),
    /// Sent from memory.
    Held(Bytes, Slot),
}

impl Covers {
    pub fn new(folder: PathBuf, pictures: Arc<dyn Pictures>) -> Arc<Self> {
        Arc::new(Self {
            folder,
            pictures,
            bodies: Arc::new(Semaphore::new(BODIES)),
            fetches: Arc::new(Semaphore::new(FETCHES)),
            reading: Arc::new(Semaphore::new(1)),
            freed: Arc::default(),
            fetching: Mutex::default(),
            bare: Mutex::default(),
            failed: Mutex::default(),
            down: Mutex::default(),
            stored: AtomicUsize::new(0),
        })
    }

    /// Waits for room for one more picture in memory. Take it before reading or
    /// fetching one.
    async fn slot(&self, fetch: Option<OwnedSemaphorePermit>) -> Option<Slot> {
        let body = Arc::clone(&self.bodies).acquire_owned().await.ok()?;
        Some(self.taken(body, fetch))
    }

    fn taken(&self, body: OwnedSemaphorePermit, fetch: Option<OwnedSemaphorePermit>) -> Slot {
        Slot {
            body: Some(body),
            _fetch: fetch,
            freed: Arc::clone(&self.freed),
        }
    }

    /// The places for reading a file. Only the holder of `reading` calls this.
    /// It does not queue for them: a queued request for two would also hold
    /// back a fetch that needs only the one that is free.
    async fn reading_places(&self) -> Option<Slot> {
        loop {
            match Arc::clone(&self.bodies).try_acquire_many_owned(PER_READING) {
                Ok(places) => return Some(self.taken(places, None)),
                Err(TryAcquireError::NoPermits) => self.freed.notified().await,
                Err(TryAcquireError::Closed) => return None,
            }
        }
    }

    /// The front cover inside the first of these files that has one.
    async fn embedded(&self, files: Vec<PathBuf>) -> Option<Picture> {
        if files.is_empty() {
            return None;
        }
        let stamped = tokio::task::spawn_blocking(move || (stamp(&files), files));
        let (stamp, files) = stamped.await.ok()?;
        let is_bare = || is_waiting(&locked(&self.bare), &stamp);
        if is_bare() {
            return None;
        }
        let one = Arc::clone(&self.reading).acquire_owned().await.ok()?;
        // Another request may have read them while this one waited.
        if is_bare() {
            return None;
        }
        let mut places = self.reading_places().await?;
        let read = tokio::task::spawn_blocking(move || {
            // Held until the reading ends, also when nobody waits for it.
            let _one = one;
            let mut all_read = true;
            let found = files.iter().find_map(|file| {
                front_cover(file).unwrap_or_else(|_| {
                    all_read = false;
                    None
                })
            });
            // The picture keeps one place. The tags are gone.
            let found = found.and_then(|bytes| {
                let body = places.body.as_mut()?.split(1)?;
                let slot = Slot {
                    body: Some(body),
                    _fetch: None,
                    freed: Arc::clone(&places.freed),
                };
                Some(Picture::Held(bytes.into(), slot))
            });
            drop(places);
            (found, all_read)
        });
        let (found, all_read) = read.await.ok()?;
        if found.is_none() && all_read {
            remember(&mut locked(&self.bare), stamp, NO_PICTURE_FOR);
        }
        found
    }

    /// The picture behind an address, or `None` if its host has none. Both
    /// answers are kept.
    async fn online(&self, url: &str) -> Result<Option<Picture>, ProviderError> {
        let file = self.folder.join(name(url));
        if let Some((kept, true)) = kept(&file).await {
            return Ok(kept);
        }
        let lock = {
            let mut fetching = locked(&self.fetching);
            fetching.retain(|_, lock| Arc::strong_count(lock) > 1);
            Arc::clone(fetching.entry(file.clone()).or_default())
        };
        let _one = lock.lock().await;
        let old = match kept(&file).await {
            Some((kept, true)) => return Ok(kept),
            old => old.map(|(kept, _)| kept),
        };
        let (bytes, slot) = match self.fetch(url, &file).await {
            Ok(Some(fetched)) => fetched,
            Ok(None) => (Bytes::new(), None),
            // An old copy is better than none.
            Err(error) => return old.ok_or(error),
        };
        let is_kept = bytes.len() <= LARGEST_KEPT && self.keep(&file, bytes.clone()).await;
        Ok(match (kind(&bytes), slot) {
            (Some(kind), _) if is_kept => Some(Picture::File(file, kind)),
            (Some(_), Some(slot)) => Some(Picture::Held(bytes, slot)),
            _ => None,
        })
    }

    /// Asks the service, once there is a place for its answer, unless that
    /// failed a short while ago. `file` stands for the address.
    async fn fetch(
        &self,
        url: &str,
        file: &Path,
    ) -> Result<Option<(Bytes, Option<Slot>)>, ProviderError> {
        let host = host(url);
        let left_alone = || {
            let just_failed =
                is_waiting(&locked(&self.down), host) || is_waiting(&locked(&self.failed), file);
            let error = || ProviderError::Unreachable("failed a short while ago".into());
            if just_failed { Err(error()) } else { Ok(()) }
        };
        left_alone()?;
        let closed = || ProviderError::Unreachable("shutting down".into());
        let fetch = Arc::clone(&self.fetches).acquire_owned().await;
        let slot = self.slot(Some(fetch.map_err(|_| closed())?)).await;
        let slot = slot.ok_or_else(closed)?;
        // The service may have failed while this request waited.
        left_alone()?;
        let error = match self.pictures.picture(url).await {
            Outcome::Results(bytes) if bytes.len() > LARGEST_FETCHED => {
                ProviderError::BadResponse("the picture is too large".into())
            }
            Outcome::Results(bytes) if kind(&bytes).is_some() => {
                return Ok(Some((bytes.into(), Some(slot))));
            }
            Outcome::Results(_) => ProviderError::BadResponse("not a picture".into()),
            Outcome::Empty => return Ok(None),
            Outcome::AccessError(error) => error,
        };
        if matches!(error, ProviderError::Unreachable(_)) {
            remember(&mut locked(&self.down), host.to_owned(), LEFT_ALONE);
        }
        remember(&mut locked(&self.failed), file.to_owned(), AFTER_A_FAILURE);
        Err(error)
    }

    /// Whether the picture is on the disk now.
    async fn keep(&self, file: &Path, bytes: Bytes) -> bool {
        let prune_now = self
            .stored
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(PRUNE_EVERY);
        let (folder, file) = (self.folder.clone(), file.to_owned());
        let written = tokio::task::spawn_blocking(move || {
            fs::create_dir_all(&folder)?;
            // Never half a file under the final name.
            let part = file.with_extension("part");
            fs::write(&part, bytes)?;
            fs::rename(&part, &file)?;
            if prune_now {
                prune(&folder, MOST_BYTES)?;
            }
            io::Result::Ok(())
        });
        match written.await {
            Ok(Ok(())) => true,
            Ok(Err(error)) => {
                tracing::warn!(%error, "could not keep a cover");
                false
            }
            Err(_) => false,
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Notes something for a while, and forgets what is old enough.
fn remember<K: Eq + Hash>(notes: &mut HashMap<K, Instant>, key: K, how_long: Duration) {
    let now = Instant::now();
    notes.retain(|_, until| now < *until);
    notes.insert(key, now + how_long);
}

fn is_waiting<K, Q>(notes: &HashMap<K, Instant>, key: &Q) -> bool
where
    K: Borrow<Q> + Eq + Hash,
    Q: Eq + Hash + ?Sized,
{
    notes.get(key).is_some_and(|until| Instant::now() < *until)
}

/// Changes when a file of the list is added, removed or written.
fn stamp(files: &[PathBuf]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for file in files {
        let meta = fs::metadata(file).ok();
        let changed = meta.as_ref().and_then(|meta| meta.modified().ok());
        (file, changed, meta.map(|meta| meta.len())).hash(&mut hasher);
    }
    hasher.finish()
}

/// Whether the folder holds songs of another album too, also in disc folders.
fn holds_other_albums(c: &Connection, album: i64, folder: &str) -> rusqlite::Result<bool> {
    // All paths from "folder/" up to the next character after "/".
    let (from, to) = (format!("{folder}/"), format!("{folder}0"));
    let mut others = c.prepare_cached(
        "SELECT path FROM file JOIN track ON track.id = file.track_id
         WHERE album_id != ?1 AND missing_since IS NULL AND path >= ?2 AND path < ?3",
    )?;
    let mut rows = others.query(rusqlite::params![album, from, to])?;
    while let Some(row) = rows.next()? {
        let path: String = row.get(0)?;
        let is_here = match path.get(from.len()..).and_then(|rest| rest.split_once('/')) {
            None => true,
            Some((disc, name)) => disc_folder(disc).is_some() && !name.contains('/'),
        };
        if is_here {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The service that an address belongs to.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// The kept answer, which is `None` where the host has no picture, and whether
/// it can be used without asking again.
async fn kept(file: &Path) -> Option<(Option<Picture>, bool)> {
    let file = file.to_owned();
    let read = tokio::task::spawn_blocking(move || {
        let meta = fs::metadata(&file)?;
        // An empty file stands for "there is no picture".
        if meta.len() == 0 {
            // Anyone may add a missing one later.
            let age = meta.modified()?.elapsed().unwrap_or_default();
            return Ok((None, age < DAY));
        }
        let kind = kind_of(&file).ok_or(io::ErrorKind::InvalidData)?;
        // A picture is never fetched again.
        io::Result::Ok((Some(Picture::File(file, kind)), true))
    });
    read.await.ok()?.ok()
}

/// The same, from the start of a file.
fn kind_of(file: &Path) -> Option<&'static str> {
    let mut start = Vec::new();
    let opened = fs::File::open(file).ok()?;
    opened.take(4).read_to_end(&mut start).ok()?;
    kind(&start)
}

/// Deletes the oldest files until the folder is within `most` bytes.
fn prune(folder: &Path, most: u64) -> io::Result<()> {
    let mut files = Vec::new();
    let mut total = 0;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        let size = meta.len().max(BLOCK);
        total += size;
        let age = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        files.push((age, size, entry.path()));
    }
    files.sort();
    for (_, size, path) in files {
        if total <= most {
            break;
        }
        fs::remove_file(path)?;
        total -= size;
    }
    Ok(())
}

/// A file name for an address: every byte that is not a letter or digit becomes
/// `_`. The addresses that are kept differ only in letters, digits and `-`.
fn name(url: &str) -> String {
    let from_path = url.split_once("://").map_or(url, |(_, rest)| rest);
    let safe = |c: char| {
        if c.is_ascii_alphanumeric() || c == '-' {
            c
        } else {
            '_'
        }
    };
    let mut name: String = from_path.chars().map(safe).collect();
    if name.len() > LONGEST_NAME {
        // The start, and an FNV-1a sum of all of it. Only letters, digits,
        // `-` and `_` are left, so any place is a character boundary.
        let sum = url.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |sum, byte| {
            (sum ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
        });
        name.truncate(LONGEST_NAME - 17);
        name.push_str(&format!("_{sum:016x}"));
    }
    name
}

fn kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xFF, 0xD8, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        _ => None,
    }
}

#[derive(Deserialize)]
pub struct Size {
    /// `small` for cards and rows.
    size: Option<String>,
}

/// The album's picture files, its songs' pictures, then its online cover and
/// those of its other editions. A source that fails is skipped.
pub async fn album_cover(
    State(app): State<App>,
    Id(id): Id<i64>,
    Query(size): Query<Size>,
    request: Request,
) -> Result<Response, Failure> {
    let (songs, addresses) = app
        .db
        .read(move |c| {
            let songs = c
                .prepare_cached(
                    "SELECT path FROM track JOIN file ON track.id = file.track_id
                     WHERE album_id = ?1 AND missing_since IS NULL
                     ORDER BY disc, number, track.id, path",
                )?
                .query_map([id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let addresses = c
                .prepare_cached(
                    "SELECT cover_url FROM album WHERE cover_url IS NOT NULL
                       AND (id = ?1 OR family_id = (SELECT family_id FROM album WHERE id = ?1))
                     ORDER BY id != ?1, release_date, id",
                )?
                .query_map([id], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((songs, addresses))
        })
        .await?;

    let (parts, _) = request.into_parts();
    // Without the music folder there may still be a cover online.
    if let Ok(root) = tokio::fs::canonicalize(&app.downloads.folders().music).await {
        let searched = root.clone();
        let found = tokio::task::spawn_blocking(move || local(&searched, &songs)).await;
        if let Ok((mut picture_file, songs)) = found {
            // A folder of several albums has at most one picture file for all
            // of them, so the picture inside the song goes first there.
            let folder = picture_file.as_ref().and_then(|(file, _)| {
                let folder = file.parent()?.strip_prefix(&root).ok()?;
                folder.to_str().map(str::to_owned)
            });
            let is_shared = match folder {
                Some(folder) => {
                    app.db
                        .read(move |c| holds_other_albums(c, id, &folder))
                        .await?
                }
                None => false,
            };
            if !is_shared
                && let Some((file, kind)) = picture_file.take()
                && let Some(answer) = send(Picture::File(file, kind), &parts, AN_HOUR).await
            {
                return Ok(answer);
            }
            if let Some(found) = app.covers.embedded(songs).await
                && let Some(answer) = send(found, &parts, AN_HOUR).await
            {
                return Ok(answer);
            }
            if let Some((file, kind)) = picture_file
                && let Some(answer) = send(Picture::File(file, kind), &parts, AN_HOUR).await
            {
                return Ok(answer);
            }
        }
    }
    let is_small = size.size.as_deref() == Some("small");
    for mut address in addresses {
        if is_small {
            address = app.covers.pictures.small(&address);
        }
        // Only a host that a provider names. A page is not a picture.
        if app.covers.pictures.serves(&address)
            && let Ok(Some(found)) = app.covers.online(&address).await
            && let Some(answer) = send(found, &parts, AN_HOUR).await
        {
            return Ok(answer);
        }
    }
    Err(Failure::NotFound)
}

/// The album's picture file with its type, and its song files. Nothing that is
/// reached through a link is taken, and no picture file from the music folder's
/// root, which belongs to no album.
fn local(root: &Path, songs: &[String]) -> (Option<(PathBuf, &'static str)>, Vec<PathBuf>) {
    let songs: Vec<PathBuf> = songs
        .iter()
        .filter_map(|path| LibraryPath::new(path).ok())
        .map(|path| root.join(path.as_str()))
        .collect();
    let own: Vec<&Path> = songs.iter().filter_map(|song| song.parent()).collect();
    let is_disc = |folder: &Path| {
        let name = folder.file_name().and_then(|name| name.to_str());
        name.is_some_and(|name| disc_folder(name).is_some())
    };
    let parents = own.iter().filter(|folder| is_disc(folder));
    let parents = parents.filter_map(|folder| folder.parent());
    let mut folders: Vec<&Path> = Vec::new();
    for folder in own.iter().copied().chain(parents) {
        if folder != root && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    let found = folders.iter().find_map(|folder| picture_file(folder));
    let songs = songs.into_iter().filter(|song| is_plain(song)).collect();
    (found, songs)
}

/// Whether this is a file that no link leads to.
fn is_plain(path: &Path) -> bool {
    path.canonicalize().is_ok_and(|real| real == path) && path.is_file()
}

fn picture_file(folder: &Path) -> Option<(PathBuf, &'static str)> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter_map(|name| {
            let wanted = |known: &&str| name.eq_ignore_ascii_case(known);
            Some((PICTURE_FILES.iter().position(wanted)?, name))
        })
        .collect();
    names.sort();
    names.into_iter().find_map(|(_, name)| {
        let file = folder.join(name);
        if !is_plain(&file) {
            return None;
        }
        // The content decides the type, not the name.
        let kind = kind_of(&file)?;
        Some((file, kind))
    })
}

fn front_cover(file: &Path) -> io::Result<Option<Vec<u8>>> {
    front_cover_in(fs::File::open(file)?)
}

fn front_cover_in(opened: impl Read + Seek) -> io::Result<Option<Vec<u8>>> {
    // The tag reader's own errors do not tell a damaged file from a disk or a
    // share that failed, so the reads are watched.
    let mut failed = false;
    let opened = Watched {
        file: opened,
        failed: &mut failed,
    };
    // A damaged file must not stop the app.
    let found = catch_unwind(AssertUnwindSafe(|| {
        let options = ParseOptions::new().read_properties(false);
        let probe = Probe::new(io::BufReader::new(opened)).options(options);
        let mut audio = probe.guess_file_type().ok()?.read().ok()?;
        let usable = |wanted: PictureType| {
            audio.tags().iter().find_map(|tag| {
                let place = tag.pictures().iter().position(|picture| {
                    let data = picture.data();
                    picture.pic_type() == wanted
                        && data.len() <= LARGEST_EMBEDDED
                        && kind(data).is_some()
                })?;
                Some((tag.tag_type(), place))
            })
        };
        // MP4 files do not say which side of the sleeve a picture shows.
        let (tag, place) =
            usable(PictureType::CoverFront).or_else(|| usable(PictureType::Other))?;
        // Taken out, not copied: the memory holds it once.
        let mut data = audio.tag_mut(tag)?.remove_picture(place).into_data();
        data.shrink_to_fit();
        Some(data)
    }));
    match found.ok().flatten() {
        None if failed => Err(io::Error::other("the file could not be read")),
        found => Ok(found),
    }
}

/// Notes a read that failed.
struct Watched<'a, R> {
    file: R,
    failed: &'a mut bool,
}

impl<R: Read> Read for Watched<'_, R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.file.read(into);
        if read
            .as_ref()
            .is_err_and(|error| error.kind() != io::ErrorKind::Interrupted)
        {
            *self.failed = true;
        }
        read
    }
}

impl<R: Seek> Seek for Watched<'_, R> {
    fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

/// `None` if it is a file that can no longer be read.
async fn send(found: Picture, request: &Parts, caching: &'static str) -> Option<Response> {
    let (mut answer, kind) = match found {
        Picture::File(file, kind) => {
            let request = Request::from_parts(request.clone(), Body::empty());
            let answer = ServeFile::new(file).try_call(request).await.ok()?;
            let answer = answer.map(Body::new);
            // The browser asked for a part that the picture does not have.
            if answer.status() == StatusCode::RANGE_NOT_SATISFIABLE {
                return Some(answer);
            }
            if !answer.status().is_success() && answer.status() != StatusCode::NOT_MODIFIED {
                return None;
            }
            (answer, kind)
        }
        Picture::Held(bytes, slot) => {
            let kind = kind(&bytes)?;
            let length = [(header::CONTENT_LENGTH, bytes.len())];
            ((length, in_pieces(bytes, slot)).into_response(), kind)
        }
    };
    let headers = answer.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(caching));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Some(answer)
}

/// A picture that is being sent, and when a piece was last taken.
struct Sending {
    /// `None` once it is all taken, or given up.
    held: Mutex<Option<(Bytes, Slot)>>,
    moved: Mutex<Instant>,
}

/// The picture goes out in copies of small pieces, so that the picture and its
/// place can be dropped even while the connection still waits for the other
/// side. The next piece that it asks for then ends it.
fn in_pieces(bytes: Bytes, slot: Slot) -> Body {
    let length = bytes.len();
    let sending = Arc::new(Sending {
        held: Mutex::new(Some((bytes, slot))),
        moved: Mutex::new(Instant::now()),
    });
    tokio::spawn(give_up_when_stalled(Arc::downgrade(&sending)));
    let pieces = futures_util::stream::unfold((sending, 0), move |(sending, at)| async move {
        if at >= length {
            return None;
        }
        let end = length.min(at + PIECE);
        let piece = {
            let mut held = locked(&sending.held);
            let piece = held
                .as_ref()
                .map(|(bytes, _)| Bytes::copy_from_slice(&bytes[at..end]));
            if end == length {
                *held = None;
            }
            piece
        };
        *locked(&sending.moved) = Instant::now();
        Some(match piece {
            Some(piece) => (Ok(piece), (sending, end)),
            None => {
                let stalled = io::Error::new(io::ErrorKind::TimedOut, "the send stalled");
                (Err(stalled), (sending, length))
            }
        })
    });
    Body::from_stream(pieces)
}

async fn give_up_when_stalled(sending: Weak<Sending>) {
    // Gone once the answer is sent or the other side has left.
    while let Some(sending) = sending.upgrade() {
        let due = *locked(&sending.moved) + STALLED;
        {
            let mut held = locked(&sending.held);
            if held.is_none() || Instant::now() >= due {
                *held = None;
                return;
            }
        }
        drop(sending);
        sleep_until(due).await;
    }
}

#[derive(Deserialize)]
pub struct Wanted {
    url: String,
}

pub async fn cover(
    State(app): State<App>,
    Query(wanted): Query<Wanted>,
    request: Request,
) -> Result<Response, Failure> {
    // Only addresses that the provider knows, or anyone could make the server
    // fetch anything.
    if !app.covers.pictures.serves(&wanted.url) {
        return Err(Failure::NotFound);
    }
    let (parts, _) = request.into_parts();
    let found = app.covers.online(&wanted.url).await;
    Ok(match found.map_err(Failure::Provider)? {
        Some(found) => send(found, &parts, FOR_GOOD)
            .await
            .ok_or(Failure::NotFound)?,
        None => {
            let caching = [(header::CACHE_CONTROL, "private, max-age=86400")];
            (StatusCode::NOT_FOUND, caching).into_response()
        }
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// Gives its bytes up to a place, and then cannot be read.
    struct Breaks(io::Cursor<Vec<u8>>, u64);

    impl Read for Breaks {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            let left = self.1.saturating_sub(self.0.position());
            if left == 0 {
                return Err(io::Error::other("the disk failed"));
            }
            let most = into.len().min(usize::try_from(left).unwrap_or(usize::MAX));
            self.0.read(&mut into[..most])
        }
    }

    impl Seek for Breaks {
        fn seek(&mut self, to: io::SeekFrom) -> io::Result<u64> {
            self.0.seek(to)
        }
    }

    /// An MP3 file with a front cover of 100 000 bytes.
    fn song_with_a_cover() -> Vec<u8> {
        let mut frame = b"\x00image/jpeg\x00\x03\x00\xff\xd8\xff".to_vec();
        frame.resize(100_000, 7);
        let mut tag = b"APIC".to_vec();
        tag.extend(u32::try_from(frame.len()).unwrap().to_be_bytes());
        tag.extend([0, 0]);
        tag.extend(&frame);
        let mut file = b"ID3\x03\x00\x00".to_vec();
        file.extend([21, 14, 7, 0].map(|shift| u8::try_from((tag.len() >> shift) & 0x7f).unwrap()));
        file.extend(&tag);
        for _ in 0..4 {
            file.extend(b"\xff\xfb\x90\x64");
            file.extend([0; 413]);
        }
        file
    }

    #[test]
    fn a_read_that_fails_partway_is_an_error_and_not_a_file_without_a_picture() {
        let song = song_with_a_cover();
        let whole = front_cover_in(io::Cursor::new(song.clone())).unwrap();
        assert!(whole.is_some());
        for place in [0, 5, 1000] {
            let broken = Breaks(io::Cursor::new(song.clone()), place);
            assert!(front_cover_in(broken).is_err(), "broke at {place}");
        }
        // A file that ends too soon is damaged, and stays so until it changes.
        let short = io::Cursor::new(song[..1000].to_vec());
        assert!(front_cover_in(short).unwrap().is_none());
    }

    #[test]
    fn pruning_deletes_the_oldest_first() {
        let folder = tempfile::tempdir().unwrap();
        for (name, seconds) in [("old", 100), ("middle", 50), ("new", 0)] {
            let file = fs::File::create(folder.path().join(name)).unwrap();
            let then = SystemTime::now() - Duration::from_secs(seconds);
            file.set_modified(then).unwrap();
        }
        prune(folder.path(), 2 * BLOCK).unwrap();
        assert!(!folder.path().join("old").exists());
        assert!(folder.path().join("middle").exists());
        assert!(folder.path().join("new").exists());
    }
}
