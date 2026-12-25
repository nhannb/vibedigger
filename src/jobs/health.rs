//! Decoding every file of the library, to find the damaged ones. Only when the
//! user asks, as it takes long.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rusqlite::params;
use serde::Serialize;

use crate::contracts::LibraryPath;
use crate::db::{Db, DbError};
use crate::library::measure::{self, MeasureError};

/// Files whose names are read at a time.
const BATCH: i64 = 200;

#[derive(Default)]
pub struct HealthJob {
    running: AtomicBool,
    done: AtomicUsize,
    total: AtomicUsize,
    damaged: AtomicUsize,
}

#[derive(Debug, Serialize)]
pub struct HealthStatus {
    pub running: bool,
    pub done: usize,
    pub total: usize,
    /// Found by the last check since the app started.
    pub damaged: usize,
}

/// Frees the job for its next run, also after a panic.
struct Running(Arc<HealthJob>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.running.store(false, Ordering::Release);
    }
}

impl HealthJob {
    pub fn status(&self) -> HealthStatus {
        HealthStatus {
            running: self.running.load(Ordering::Acquire),
            done: self.done.load(Ordering::Relaxed),
            total: self.total.load(Ordering::Relaxed),
            damaged: self.damaged.load(Ordering::Relaxed),
        }
    }

    /// Starts a check and returns at once. False if one is already running.
    pub fn start(self: &Arc<Self>, db: Db, music: PathBuf) -> bool {
        if self.running.swap(true, Ordering::AcqRel) {
            return false;
        }
        let running = Running(Arc::clone(self));
        for count in [&self.done, &self.total, &self.damaged] {
            count.store(0, Ordering::Relaxed);
        }
        tokio::spawn(async move {
            if let Err(error) = running.0.run(&db, &music).await {
                tracing::error!(%error, "could not check the files");
            }
        });
        true
    }

    /// One file after the other, so that the server stays usable.
    async fn run(&self, db: &Db, music: &std::path::Path) -> Result<(), DbError> {
        const FILES: &str = "FROM file WHERE missing_since IS NULL AND read_error IS NULL";
        let total = db.read(|c| {
            let sql = format!("SELECT count(*) {FILES}");
            c.query_row(&sql, [], |row| row.get::<_, i64>(0))
        });
        let total = usize::try_from(total.await?).unwrap_or(0);
        self.total.store(total, Ordering::Relaxed);
        let mut last = 0;
        loop {
            let batch = db.read(move |c| {
                c.prepare(&format!(
                    "SELECT id, path, duration_ms {FILES} AND id > ?1 ORDER BY id LIMIT ?2"
                ))?
                .query_map([last, BATCH], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
            });
            let batch = batch.await?;
            let Some(&(end, ..)) = batch.last() else {
                return Ok(());
            };
            last = end;
            for (id, path, stated) in batch {
                let Ok(path) = LibraryPath::new(&path) else {
                    continue;
                };
                let full = music.join(path.as_str());
                let reason = match measure::decode(&full).await {
                    Ok(seconds) => {
                        let stated = stated.unwrap_or(0) as f64 / 1000.0;
                        (seconds + 3.0 < stated).then(|| {
                            format!("It breaks off after {seconds:.0} of {stated:.0} seconds")
                        })
                    }
                    // It can have gone meanwhile.
                    Err(MeasureError::Unreadable(reason)) if full.is_file() => {
                        Some(format!("It is damaged: {reason}"))
                    }
                    Err(MeasureError::Unreadable(_)) => None,
                    // Without ffmpeg nothing can be said about any file.
                    Err(error @ MeasureError::NoProgram(_)) => {
                        tracing::warn!(%error, "stopped checking the files");
                        return Ok(());
                    }
                    Err(error) => Some(error.to_string()),
                };
                if let Some(reason) = reason {
                    self.damaged.fetch_add(1, Ordering::Relaxed);
                    db.write(move |tx| {
                        tx.execute(
                            "UPDATE file SET read_error = ?2 WHERE id = ?1",
                            params![id, reason],
                        )
                    })
                    .await?;
                }
                self.done.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}
