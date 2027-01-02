//! Album covers: the pictures beside and inside the music files, and the ones
//! online. A copy of each picture from a slow host is kept, so that it is
//! fetched once and not again on every visit.

use std::collections::HashMap;
use std::fs;
use std::io::{self, Read};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::extract::{Path as Id, Query, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use lofty::config::ParseOptions;
use lofty::file::TaggedFileExt;
use lofty::picture::PictureType;
use lofty::probe::Probe;
use serde::Deserialize;
use tokio::sync::{Mutex as AsyncMutex, Semaphore};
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
/// As many as a browser asks one host at once.
const AT_ONCE: usize = 6;
/// The folder is measured again after this many new files.
const PRUNE_EVERY: usize = 100;
/// A larger picture inside a song file is not a cover that a page needs.
const LARGEST_EMBEDDED: usize = 5 * 1024 * 1024;
/// The picture files of an album folder, the preferred first.
const PICTURE_FILES: [&str; 4] = ["cover.jpg", "cover.png", "folder.jpg", "folder.png"];
/// For an album's own cover, which can change.
const AN_HOUR: &str = "private, max-age=3600";

pub struct Covers {
    folder: PathBuf,
    pictures: Arc<dyn Pictures>,
    slots: Semaphore,
    /// Reading the pictures inside a file takes the memory for all of them, so
    /// one file is read at a time.
    reading: Arc<Semaphore>,
    /// So that two requests for one cover fetch it once.
    fetching: Mutex<HashMap<PathBuf, Arc<AsyncMutex<()>>>>,
    stored: AtomicUsize,
}

impl Covers {
    pub fn new(folder: PathBuf, pictures: Arc<dyn Pictures>) -> Arc<Self> {
        Arc::new(Self {
            folder,
            pictures,
            slots: Semaphore::new(AT_ONCE),
            reading: Arc::new(Semaphore::new(1)),
            fetching: Mutex::default(),
            stored: AtomicUsize::new(0),
        })
    }

    /// The front cover inside the first of these files that has one.
    async fn embedded(&self, files: Vec<PathBuf>) -> Option<Vec<u8>> {
        let one = Arc::clone(&self.reading).acquire_owned().await.ok()?;
        let read = tokio::task::spawn_blocking(move || {
            // Held until the reading ends, also when nobody waits for it.
            let _one = one;
            files.iter().find_map(|file| front_cover(file))
        });
        read.await.ok()?
    }

    /// The picture, or `None` if its host has none. Both answers are kept.
    async fn get(&self, url: &str) -> Result<Option<Vec<u8>>, ProviderError> {
        let file = self.folder.join(name(url));
        if let Some((bytes, true)) = kept(&file).await {
            return Ok(found(bytes));
        }
        let lock = {
            let mut fetching = self.fetching.lock().unwrap_or_else(PoisonError::into_inner);
            fetching.retain(|_, lock| Arc::strong_count(lock) > 1);
            Arc::clone(fetching.entry(file.clone()).or_default())
        };
        let _one = lock.lock().await;
        let old = kept(&file).await;
        if let Some((bytes, true)) = &old {
            return Ok(found(bytes.clone()));
        }
        let _slot = self.slots.acquire().await;
        let bytes = match self.pictures.picture(url).await {
            Outcome::Results(bytes) if kind(&bytes).is_some() => bytes,
            Outcome::Empty => Vec::new(),
            // An old copy is better than none.
            other => {
                return match (old, other) {
                    (Some((bytes, _)), _) => Ok(found(bytes)),
                    (None, Outcome::AccessError(error)) => Err(error),
                    (None, _) => Err(ProviderError::BadResponse("not a picture".into())),
                };
            }
        };
        if bytes.len() <= LARGEST_KEPT {
            self.keep(&file, &bytes).await;
        }
        Ok(found(bytes))
    }

    async fn keep(&self, file: &Path, bytes: &[u8]) {
        let prune_now = self
            .stored
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(PRUNE_EVERY);
        let (folder, file, bytes) = (self.folder.clone(), file.to_owned(), bytes.to_vec());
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
        if let Ok(Err(error)) = written.await {
            tracing::warn!(%error, "could not keep a cover");
        }
    }
}

/// An empty file stands for "there is no picture".
fn found(bytes: Vec<u8>) -> Option<Vec<u8>> {
    Some(bytes).filter(|bytes| !bytes.is_empty())
}

/// The kept answer, and whether it can be used without asking again.
async fn kept(file: &Path) -> Option<(Vec<u8>, bool)> {
    let file = file.to_owned();
    let read = tokio::task::spawn_blocking(move || {
        let age = fs::metadata(&file)?
            .modified()?
            .elapsed()
            .unwrap_or_default();
        let bytes = fs::read(&file)?;
        // A picture is never fetched again. Anyone may add a missing one later.
        let fresh = !bytes.is_empty() || age < DAY;
        io::Result::Ok((bytes, fresh))
    });
    read.await.ok()?.ok()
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
    from_path.chars().map(safe).collect()
}

fn kind(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xFF, 0xD8, ..] => Some("image/jpeg"),
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        _ => None,
    }
}

/// The album's picture files, its songs' pictures, then its online cover and
/// those of its other editions. A source that fails is skipped.
pub async fn album_cover(
    State(app): State<App>,
    Id(id): Id<i64>,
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

    // Without the music folder there may still be a cover online.
    if let Ok(root) = tokio::fs::canonicalize(&app.downloads.folders().music).await {
        let found = tokio::task::spawn_blocking(move || local(&root, &songs)).await;
        if let Ok((picture_file, songs)) = found {
            if let Some((file, kind)) = picture_file
                && let Some(answer) = send_file(file, kind, request).await
            {
                return Ok(answer);
            }
            if let Some(bytes) = app.covers.embedded(songs).await {
                return Ok(picture(bytes, AN_HOUR));
            }
        }
    }
    for address in addresses {
        // Only a host that a provider names. A page is not a picture.
        if app.covers.pictures.is_slow(&address)
            && let Ok(Some(bytes)) = app.covers.get(&address).await
        {
            return Ok(picture(bytes, AN_HOUR));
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
        let mut start = Vec::new();
        let opened = fs::File::open(&file).ok()?;
        opened.take(4).read_to_end(&mut start).ok()?;
        Some((file, kind(&start)?))
    })
}

fn front_cover(file: &Path) -> Option<Vec<u8>> {
    // A damaged file must not stop the app.
    catch_unwind(AssertUnwindSafe(|| {
        let options = ParseOptions::new().read_properties(false);
        let probe = Probe::open(file).ok()?.options(options);
        let audio = probe.guess_file_type().ok()?.read().ok()?;
        let usable = |wanted: PictureType| {
            audio
                .tags()
                .iter()
                .flat_map(|tag| tag.pictures())
                .filter(|picture| picture.pic_type() == wanted)
                .map(|picture| picture.data())
                .find(|data| data.len() <= LARGEST_EMBEDDED && kind(data).is_some())
        };
        // MP4 files do not say which side of the sleeve a picture shows.
        let found = usable(PictureType::CoverFront).or_else(|| usable(PictureType::Other));
        found.map(<[u8]>::to_vec)
    }))
    .ok()
    .flatten()
}

/// Streams a picture file. `None` if it can no longer be read.
async fn send_file(file: PathBuf, kind: &'static str, request: Request) -> Option<Response> {
    let answer = ServeFile::new(file).try_call(request).await.ok()?;
    let mut answer = answer.map(Body::new);
    if !answer.status().is_success() && answer.status() != StatusCode::NOT_MODIFIED {
        return None;
    }
    let headers = answer.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(AN_HOUR));
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    Some(answer)
}

/// Every picture that is sent from memory goes out through here.
fn picture(bytes: Vec<u8>, caching: &'static str) -> Response {
    let headers = [
        (header::CONTENT_TYPE, kind(&bytes).unwrap_or("image/jpeg")),
        (header::CACHE_CONTROL, caching),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (headers, bytes).into_response()
}

#[derive(Deserialize)]
pub struct Wanted {
    url: String,
}

pub async fn cover(
    State(app): State<App>,
    Query(wanted): Query<Wanted>,
) -> Result<Response, Failure> {
    // Only addresses that the provider knows, or anyone could make the server
    // fetch anything.
    if !app.covers.pictures.is_slow(&wanted.url) {
        return Err(Failure::NotFound);
    }
    let found = app.covers.get(&wanted.url).await;
    Ok(match found.map_err(Failure::Provider)? {
        Some(bytes) => picture(bytes, "private, max-age=31536000, immutable"),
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
