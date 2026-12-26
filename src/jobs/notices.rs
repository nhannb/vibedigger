//! Telling the media server which folders changed.
//!
//! The folders wait in the database until the server has heard of them, so an
//! import never has to wait for a server that is switched off.

use std::sync::Arc;
use std::time::Duration;

use rusqlite::params;
use tokio::sync::Notify;
use tokio::time::sleep;

use crate::contracts::{LibraryPath, MediaServer};
use crate::db::{Db, DbError};
use crate::library::scan::unix_now;

/// Wait for each folder to go quiet after its last write.
const QUIET_SECONDS: i64 = 180;
const TRY_AGAIN: Duration = Duration::from_secs(300);

pub struct NoticeJob {
    db: Db,
    server: Option<Arc<dyn MediaServer>>,
    changed: Notify,
}

impl NoticeJob {
    pub fn new(db: Db, server: Option<Arc<dyn MediaServer>>) -> Arc<Self> {
        Arc::new(Self {
            db,
            server,
            changed: Notify::new(),
        })
    }

    /// Call it after folders were added to the list.
    pub fn tell(&self) {
        self.changed.notify_one();
    }

    pub async fn run(self: Arc<Self>) {
        loop {
            let wait = match self.send_at(unix_now()).await {
                Ok((true, next)) => next,
                Ok((false, _)) => Some(TRY_AGAIN),
                Err(error) => {
                    tracing::error!(%error, "could not read the changed folders");
                    Some(TRY_AGAIN)
                }
            };
            match wait {
                Some(wait) => sleep(wait).await,
                None => self.changed.notified().await,
            }
        }
    }

    /// Sends settled folders. False if the server did not take it.
    pub async fn send(&self) -> Result<bool, DbError> {
        self.send_at(unix_now()).await.map(|(ok, _)| ok)
    }

    async fn send_at(&self, now: i64) -> Result<(bool, Option<Duration>), DbError> {
        let mut waiting: Vec<(String, i64)> = self
            .db
            .read(|c| {
                c.prepare("SELECT path, changed_at FROM changed_folder ORDER BY path")?
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect()
            })
            .await?;
        // A busy album must not delay unrelated folders. Recheck the oldest
        // pending deadline even when no further notifications arrive.
        let mut next = None;
        waiting.retain(|&(_, at)| {
            let remaining = QUIET_SECONDS - now.saturating_sub(at).max(0);
            if remaining <= 0 || self.server.is_none() {
                return true;
            }
            let delay = Duration::from_secs(remaining as u64);
            next = Some(next.map_or(delay, |old: Duration| old.min(delay)));
            false
        });
        if waiting.is_empty() {
            return Ok((true, next));
        }
        if let Some(server) = &self.server {
            let folders: Vec<LibraryPath> = waiting
                .iter()
                .filter_map(|(path, _)| LibraryPath::new(path).ok())
                .collect();
            if let Err(error) = server.folders_changed(&folders).await {
                let (name, count) = (server.name(), folders.len());
                tracing::warn!(%error, count, "{name} did not take the changed folders");
                return Ok((false, None));
            }
        }
        self.db
            .write(move |tx| {
                // One that changed again meanwhile stays.
                let sql = "DELETE FROM changed_folder WHERE path = ?1 AND changed_at = ?2";
                let mut delete = tx.prepare(sql)?;
                for (path, at) in &waiting {
                    delete.execute(params![path, at])?;
                }
                Ok(())
            })
            .await?;
        Ok((true, next))
    }
}
