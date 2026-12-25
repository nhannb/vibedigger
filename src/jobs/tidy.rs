//! Making, applying and undoing the plans of the library tasks, one at a time.

use std::sync::Arc;
use std::time::Duration;

use rusqlite::params;
use tokio::sync::Mutex;

use super::{DiscographyJob, NoticeJob, ScanJob};
use crate::db::{Db, DbError};
use crate::library::moves::{self, Folders};
use crate::library::scan::unix_now;
use crate::library::tidy::{self, Task};
use crate::preferences::Preferences;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
/// The quarantine, the recycle bin and old plans are kept for this long.
const KEEP_SECONDS: i64 = 30 * 24 * 60 * 60;

pub struct TidyJob {
    db: Db,
    folders: Folders,
    discography: Arc<DiscographyJob>,
    notices: Arc<NoticeJob>,
    /// Held while files or plans change.
    busy: Mutex<()>,
}

impl TidyJob {
    pub fn new(
        db: Db,
        folders: Folders,
        discography: Arc<DiscographyJob>,
        notices: Arc<NoticeJob>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            folders,
            discography,
            notices,
            busy: Mutex::new(()),
        })
    }

    /// Call it at the start.
    pub async fn recover(&self) -> Result<(), DbError> {
        self.db.write(tidy::recover).await
    }

    /// Starts to look for what a task would change, and answers the plan.
    pub async fn make(self: &Arc<Self>, task: Task) -> Result<i64, DbError> {
        let plan = self.db.write(move |tx| tidy::begin(tx, task)).await?;
        let job = Arc::clone(self);
        tokio::spawn(async move {
            let _busy = job.busy.lock().await;
            job.make_now(plan, task).await;
        });
        Ok(plan)
    }

    async fn make_now(&self, plan: i64, task: Task) {
        let note = match self.make_whole(plan, task).await {
            Ok(note) => note,
            Err(error) => {
                tracing::error!(%error, ?task, "could not make the plan");
                Some("The app failed. Its log says why".into())
            }
        };
        let Some(note) = note else { return };
        let saved = self.db.write(move |tx| {
            tx.execute(
                "UPDATE plan SET state = 'ready', note = ?2 WHERE id = ?1",
                params![plan, note],
            )
        });
        if let Err(error) = saved.await {
            tracing::error!(%error, "could not save the plan");
        }
    }

    /// Answers what the plan leaves out, if anything.
    async fn make_whole(&self, plan: i64, task: Task) -> Result<Option<String>, DbError> {
        let mut unread = 0;
        if task == Task::Merge {
            for album in self.db.read(tidy::unread_targets).await? {
                if let Err(error) = self.discography.open_album(album).await? {
                    tracing::warn!(%error, album, "could not read an edition's songs");
                    unread += 1;
                }
            }
        }
        let (db, folders) = (self.db.clone(), self.folders.clone());
        let make = move || tidy::make(&db, &folders, plan, task);
        blocking(make).await?;
        Ok((unread > 0).then(|| {
            format!("The songs of {unread} editions could not be read, so these are left out")
        }))
    }

    /// Makes the chosen changes. False if the plan was not ready.
    pub async fn apply(self: &Arc<Self>, plan: i64) -> Result<bool, DbError> {
        let is_ready = self.db.write(move |tx| tidy::start_applying(tx, plan));
        if !is_ready.await? {
            return Ok(false);
        }
        let job = Arc::clone(self);
        tokio::spawn(async move {
            let _busy = job.busy.lock().await;
            job.apply_now(plan).await;
        });
        Ok(true)
    }

    async fn apply_now(&self, plan: i64) {
        let (db, folders) = (self.db.clone(), self.folders.clone());
        if let Err(error) = blocking(move || tidy::apply(&db, &folders, plan)).await {
            tracing::error!(%error, plan, "could not apply the plan");
            // The rest can be applied later.
            let again = self.db.write(move |tx| {
                let sql = "UPDATE plan SET state = 'ready' WHERE id = ?1 AND state = 'applying'";
                tx.execute(sql, [plan])
            });
            if let Err(error) = again.await {
                tracing::error!(%error, plan, "could not save the plan");
            }
        }
        self.notices.tell();
    }

    /// Takes back every run from the newest down to this one. Answers how many
    /// files could not go, or nothing if this plan has none to take back.
    pub async fn undo(&self, plan: i64) -> Result<Option<usize>, DbError> {
        let _busy = self.busy.lock().await;
        let runs = self.db.read(tidy::runs).await?;
        let Some(last) = runs.iter().position(|run| run.id == plan) else {
            return Ok(None);
        };
        let plans: Vec<i64> = runs[..=last].iter().map(|run| run.id).collect();
        let (db, folders) = (self.db.clone(), self.folders.clone());
        let failed = blocking(move || {
            plans.into_iter().try_fold(0, |failed, plan| {
                Ok(failed + tidy::undo(&db, &folders, plan)?)
            })
        })
        .await?;
        self.notices.tell();
        Ok(Some(failed))
    }

    /// After each scan: the tasks that the user lets run on their own.
    pub async fn run_after(self: Arc<Self>, scan: Arc<ScanJob>) {
        loop {
            scan.next_success().await;
            if let Err(error) = self.run_automatic().await {
                tracing::error!(%error, "could not tidy the library");
            }
        }
    }

    pub async fn run_automatic(&self) -> Result<(), DbError> {
        let automatic = self.db.read(Preferences::load).await?.automatic;
        for task in Task::ALL {
            let is_on = match task {
                Task::Merge => automatic.merge,
                Task::Duplicates => automatic.duplicates,
                Task::Retag => automatic.retag,
                Task::Rename => automatic.rename,
                Task::Lyrics => automatic.lyrics,
            };
            if !is_on {
                continue;
            }
            let _busy = self.busy.lock().await;
            let plan = self.db.write(move |tx| tidy::begin(tx, task)).await?;
            self.make_now(plan, task).await;
            // A plan without changes would only push out one that can be undone.
            let has_work = self.db.write(move |tx| {
                let sql = "SELECT EXISTS (SELECT 1 FROM plan_change
                                          WHERE plan_id = ?1 AND is_chosen = 1)";
                let has_work: bool = tx.query_row(sql, [plan], |row| row.get(0))?;
                Ok(has_work && tidy::start_applying(tx, plan)?)
            });
            if has_work.await? {
                tracing::info!(?task, plan, "tidying the library");
                self.apply_now(plan).await;
            }
        }
        Ok(())
    }

    /// Empties the bins of what is a month old.
    pub async fn clean_daily(self: Arc<Self>) {
        let mut every = tokio::time::interval(DAY);
        loop {
            every.tick().await;
            if let Err(error) = self.clean().await {
                tracing::error!(%error, "could not empty the recycle bin");
            }
        }
    }

    async fn clean(&self) -> Result<(), DbError> {
        let _busy = self.busy.lock().await;
        let (db, folders) = (self.db.clone(), self.folders.clone());
        let emptied =
            tokio::task::spawn_blocking(move || moves::delete_older(&db, &folders, KEEP_SECONDS));
        match emptied.await {
            Ok(Err(moves::MoveError::Database(error))) => return Err(error),
            Ok(Err(error)) => tracing::warn!(%error, "could not delete an old file"),
            Ok(Ok(())) => {}
            Err(_) => return Err(DbError::Stopped),
        }
        let before = unix_now() - KEEP_SECONDS;
        self.db
            .write(move |tx| tidy::forget_older(tx, before))
            .await
    }
}

async fn blocking<T, F>(task: F) -> Result<T, DbError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, DbError> + Send + 'static,
{
    tokio::task::spawn_blocking(task)
        .await
        .map_err(|_| DbError::Stopped)?
}
