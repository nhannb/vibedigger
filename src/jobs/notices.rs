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

/// Changes that come this close together go into one notice.
const TOGETHER: Duration = Duration::from_secs(20);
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
            let wait = match self.send().await {
                Ok(true) => None,
                Ok(false) => Some(TRY_AGAIN),
                Err(error) => {
                    tracing::error!(%error, "could not read the changed folders");
                    Some(TRY_AGAIN)
                }
            };
            match wait {
                Some(wait) => sleep(wait).await,
                None => {
                    self.changed.notified().await;
                    sleep(TOGETHER).await;
                }
            }
        }
    }

    /// Sends what is on the list. False if the server did not take it.
    pub async fn send(&self) -> Result<bool, DbError> {
        let waiting: Vec<(String, i64)> = self
            .db
            .read(|c| {
                c.prepare("SELECT path, changed_at FROM changed_folder ORDER BY path")?
                    .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
                    .collect()
            })
            .await?;
        if waiting.is_empty() {
            return Ok(true);
        }
        if let Some(server) = &self.server {
            let folders: Vec<LibraryPath> = waiting
                .iter()
                .filter_map(|(path, _)| LibraryPath::new(path).ok())
                .collect();
            if let Err(error) = server.folders_changed(&folders).await {
                let (name, count) = (server.name(), folders.len());
                tracing::warn!(%error, count, "{name} did not take the changed folders");
                return Ok(false);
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
        Ok(true)
    }
}
