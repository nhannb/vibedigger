//! Work that runs in the background. A job never runs twice at once.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use tokio::sync::Notify;

use crate::db::{Db, DbError};
use crate::library::scan::{self, Progress, unix_now};

mod about;
mod backup;
mod discography;
mod discovery;
mod downloads;
mod health;
mod imports;
mod lyrics;
mod notices;
pub mod playlists;
mod tidy;
mod torrents;

pub use backup::back_up_daily;
pub use discography::DiscographyJob;
pub use discovery::{Discovery, DiscoveryJob};
pub use downloads::{DownloadJob, Patience, Refused};
pub use health::{HealthJob, HealthStatus};
pub use imports::{ImportJob, Tick};
pub use lyrics::LyricsJob;
pub use notices::NoticeJob;
pub use tidy::TidyJob;
pub use torrents::{TorrentJob, TorrentPatience};

const SCAN: &str = "scan";
const SCAN_EVERY: Duration = Duration::from_secs(60 * 60);

pub struct ScanJob {
    db: Db,
    music_dir: PathBuf,
    running: AtomicBool,
    progress: Progress,
    finished: Notify,
    health: Arc<HealthJob>,
}

#[derive(Debug, Serialize)]
pub struct ScanStatus {
    pub running: bool,
    pub done: usize,
    pub total: usize,
    pub finished_at: Option<i64>,
    /// The last finished scan: its report, or why it stopped.
    pub last: Option<serde_json::Value>,
}

/// Frees the job for its next run, also after a panic.
struct Running(Arc<ScanJob>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.running.store(false, Ordering::Release);
    }
}

impl ScanJob {
    pub fn new(db: Db, music_dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            db,
            music_dir,
            running: AtomicBool::new(false),
            progress: Progress::default(),
            finished: Notify::new(),
            health: Arc::default(),
        })
    }

    /// Starts a scan and returns at once. False if one is already running.
    pub fn start(self: &Arc<Self>, accept_missing: bool) -> bool {
        if self.running.swap(true, Ordering::AcqRel) {
            return false;
        }
        let running = Running(Arc::clone(self));
        self.progress.done.store(0, Ordering::Relaxed);
        self.progress.total.store(0, Ordering::Relaxed);
        tokio::spawn(async move {
            if let Err(error) = running.0.run(accept_missing).await {
                tracing::error!(%error, "could not record the scan");
            }
        });
        true
    }

    /// Scans at the start and then every hour.
    pub async fn run_hourly(self: Arc<Self>) {
        let mut every = tokio::time::interval(SCAN_EVERY);
        loop {
            every.tick().await;
            self.start(false);
        }
    }

    pub async fn status(&self) -> Result<ScanStatus, DbError> {
        let last = self
            .db
            .read(|c| {
                c.query_row(
                    "SELECT finished_at, result FROM job_run WHERE job = ?1",
                    [SCAN],
                    |row| {
                        Ok((
                            row.get::<_, Option<i64>>(0)?,
                            row.get::<_, Option<String>>(1)?,
                        ))
                    },
                )
                .optional()
            })
            .await?;
        let (finished_at, result) = last.unwrap_or_default();
        Ok(ScanStatus {
            running: self.running.load(Ordering::Acquire),
            done: self.progress.done.load(Ordering::Relaxed),
            total: self.progress.total.load(Ordering::Relaxed),
            finished_at,
            last: result.and_then(|text| serde_json::from_str(&text).ok()),
        })
    }

    async fn run(self: &Arc<Self>, accept_missing: bool) -> Result<(), DbError> {
        let started = unix_now();
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO job_run (job, started_at) VALUES (?1, ?2)
                     ON CONFLICT (job) DO UPDATE SET started_at = excluded.started_at",
                    params![SCAN, started],
                )
            })
            .await?;
        let job = Arc::clone(self);
        let outcome = tokio::task::spawn_blocking(move || {
            scan::scan(&job.db, &job.music_dir, accept_missing, &job.progress)
        })
        .await;
        let is_good = matches!(outcome, Ok(Ok(_)));
        let result = match outcome {
            Ok(Ok(report)) => {
                tracing::info!(?report, "scan finished");
                serde_json::json!({ "report": report })
            }
            Ok(Err(error)) => {
                tracing::warn!(%error, "scan stopped");
                let can_accept = matches!(error, scan::ScanError::TooManyLost { .. });
                serde_json::json!({ "error": error.to_string(), "can_accept": can_accept })
            }
            Err(_) => serde_json::json!({ "error": "the scan crashed. The log says why" }),
        };
        self.db
            .write(move |tx| {
                tx.execute(
                    "UPDATE job_run SET finished_at = ?2, result = ?3 WHERE job = ?1",
                    params![SCAN, unix_now(), result.to_string()],
                )
            })
            .await?;
        if is_good {
            self.finished.notify_one();
        }
        Ok(())
    }

    /// Decodes every file, unless that is going on already.
    pub fn check_files(&self) -> bool {
        self.health.start(self.db.clone(), self.music_dir.clone())
    }

    pub fn health(&self) -> HealthStatus {
        self.health.status()
    }

    /// Waits for the next scan that went through.
    pub async fn next_success(&self) {
        self.finished.notified().await;
    }
}
