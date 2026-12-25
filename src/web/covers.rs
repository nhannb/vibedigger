//! Keeps a copy of the covers whose host is slow, so that each is fetched once
//! and not again on every visit.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

use super::{App, Failure};
use crate::contracts::{Outcome, Pictures, ProviderError};

/// Room for about ten thousand small covers.
const MOST_BYTES: u64 = 200 * 1024 * 1024;
/// A small cover is far under this. A larger file is served but not kept.
const LARGEST_KEPT: usize = 1024 * 1024;
/// A file takes a block of the disk, even an empty one.
const BLOCK: u64 = 4096;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const FRESH: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// As many as a browser asks one host at once.
const AT_ONCE: usize = 6;
/// The folder is measured again after this many new files.
const PRUNE_EVERY: usize = 100;

pub struct Covers {
    folder: PathBuf,
    pictures: Arc<dyn Pictures>,
    slots: Semaphore,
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
            fetching: Mutex::default(),
            stored: AtomicUsize::new(0),
        })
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

/// The kept answer, and whether it is new enough to use without asking again.
/// A missing picture may be added by anyone, so that answer ages sooner.
async fn kept(file: &Path) -> Option<(Vec<u8>, bool)> {
    let file = file.to_owned();
    let read = tokio::task::spawn_blocking(move || {
        let age = fs::metadata(&file)?
            .modified()?
            .elapsed()
            .unwrap_or_default();
        let bytes = fs::read(&file)?;
        let limit = if bytes.is_empty() { DAY } else { FRESH };
        io::Result::Ok((bytes, age < limit))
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
        Some(bytes) => {
            let headers = [
                (header::CONTENT_TYPE, kind(&bytes).unwrap_or("image/jpeg")),
                (header::CACHE_CONTROL, "private, max-age=2592000"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ];
            (headers, bytes).into_response()
        }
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
