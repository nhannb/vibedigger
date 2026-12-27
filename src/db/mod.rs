//! One SQLite file and a small pool of connections.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, Transaction, TransactionBehavior};
use rusqlite_migration::{M, Migrations};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

/// Each open connection costs memory, and more than this gains nothing here.
const CONNECTIONS: usize = 4;

/// Applied in order. Never edit one that has been released: add another.
fn migrations() -> Migrations<'static> {
    Migrations::new(vec![
        M::up(include_str!("migrations/001_library.sql")),
        M::up(include_str!("migrations/002_scan.sql")),
        M::up(include_str!("migrations/003_discography.sql")).foreign_key_check(),
        M::up(include_str!("migrations/004_about.sql")),
        M::up(include_str!("migrations/005_downloads.sql")),
        M::up(include_str!("migrations/006_import.sql")),
        M::up(include_str!("migrations/007_tidy.sql")),
        M::up(include_str!("migrations/008_discovery.sql")),
        M::up(include_str!("migrations/009_biographies.sql")),
        M::up(include_str!("migrations/010_search_and_import.sql")),
        M::up(include_str!("migrations/011_lyrics.sql")).foreign_key_check(),
        M::up(include_str!("migrations/012_torrents.sql")),
        M::up(include_str!("migrations/013_latest.sql")),
        M::up(include_str!("migrations/014_import_score.sql")),
        M::up(include_str!("migrations/015_deleted.sql")),
        M::up(include_str!("migrations/016_guest_credits.sql")),
        M::up(include_str!("migrations/017_playlists.sql")),
        M::up(include_str!("migrations/018_playlist_sync.sql")),
        // 019: Rebuild recording links once, even for unchanged files.
        M::up_with_hook("", |tx: &Transaction| {
            let mut artists = tx.prepare("SELECT id FROM artist ORDER BY id")?;
            for artist in artists.query_map([], |r| r.get(0))? {
                crate::library::catalogue::link_songs(tx, artist?)?;
            }
            Ok(())
        }),
    ])
}

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("cannot create the data folder: {0}")]
    Folder(#[from] std::io::Error),
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("cannot update the database layout: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("a database task stopped early")]
    Stopped,
}

#[derive(Clone)]
pub struct Db {
    idle: Arc<Mutex<Vec<Connection>>>,
    slots: Arc<Semaphore>,
}

impl Db {
    /// Opens the file, creating it if needed, and updates its layout.
    pub fn open(file: &Path) -> Result<Self, DbError> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let mut connections = vec![connect(file)?];
        // A migration that copies a table drops the old one, and that must not
        // delete the rows that point to it.
        connections[0].pragma_update(None, "foreign_keys", false)?;
        migrations().to_latest(&mut connections[0])?;
        connections[0].pragma_update(None, "foreign_keys", true)?;
        while connections.len() < CONNECTIONS {
            connections.push(connect(file)?);
        }
        Ok(Self {
            idle: Arc::new(Mutex::new(connections)),
            slots: Arc::new(Semaphore::new(CONNECTIONS)),
        })
    }

    /// Runs a query away from the async threads. Waits if all connections are
    /// in use, so there are never more database threads than connections.
    pub async fn read<T, F>(&self, query: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        self.run(move |connection| query(connection)).await
    }

    /// Runs changes that are all kept, or all dropped if one fails.
    pub async fn write<T, F>(&self, changes: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction<'_>) -> rusqlite::Result<T> + Send + 'static,
    {
        self.run(move |connection| {
            // Taking the write lock at the start means waiting for another
            // writer, instead of failing halfway through.
            let transaction =
                connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let value = changes(&transaction)?;
            transaction.commit()?;
            Ok(value)
        })
        .await
    }

    /// The same for a blocking thread, which may wait. Async code must not.
    pub fn read_blocking<T, F>(&self, query: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        Handle::current().block_on(self.read(query))
    }

    pub fn write_blocking<T, F>(&self, changes: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&Transaction<'_>) -> rusqlite::Result<T> + Send + 'static,
    {
        Handle::current().block_on(self.write(changes))
    }

    async fn run<T, F>(&self, task: F) -> Result<T, DbError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    {
        let slot = Arc::clone(&self.slots)
            .acquire_owned()
            .await
            .map_err(|_| DbError::Stopped)?;
        let idle = Arc::clone(&self.idle);
        tokio::task::spawn_blocking(move || {
            // Fields drop in order: the connection goes back before the slot
            // is freed, even if the task panics.
            let mut borrowed = Borrowed {
                connection: lock(&idle).pop(),
                idle: Arc::clone(&idle),
                _slot: slot,
            };
            let connection = borrowed.connection.as_mut().ok_or(DbError::Stopped)?;
            Ok(task(connection)?)
        })
        .await
        .map_err(|_| DbError::Stopped)?
    }
}

struct Borrowed {
    connection: Option<Connection>,
    idle: Arc<Mutex<Vec<Connection>>>,
    _slot: tokio::sync::OwnedSemaphorePermit,
}

impl Drop for Borrowed {
    fn drop(&mut self) {
        lock(&self.idle).extend(self.connection.take());
    }
}

/// The list is only ever pushed to and popped from, so it stays usable even if
/// a thread stopped while holding it.
fn lock(idle: &Mutex<Vec<Connection>>) -> std::sync::MutexGuard<'_, Vec<Connection>> {
    idle.lock().unwrap_or_else(PoisonError::into_inner)
}

fn connect(file: &Path) -> rusqlite::Result<Connection> {
    let connection = Connection::open(file)?;
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    connection.pragma_update(None, "foreign_keys", true)?;
    // Negative means kilobytes: 2 MB for each connection.
    connection.pragma_update(None, "cache_size", -2000)?;
    Ok(connection)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> (tempfile::TempDir, Db) {
        let folder = tempfile::tempdir().unwrap();
        let db = Db::open(&folder.path().join("data/test.db")).unwrap();
        (folder, db)
    }

    async fn artists(db: &Db) -> i64 {
        db.read(|c| c.query_row("SELECT count(*) FROM artist", [], |r| r.get(0)))
            .await
            .unwrap()
    }

    const ADD: &str = "INSERT INTO artist (name, name_key) VALUES ('Air', 'air')";

    #[test]
    fn upgrade_separates_solo_and_duet_without_queueing_a_possible_copy() {
        use crate::library::home;
        let mut c = Connection::open_in_memory().unwrap();
        migrations().to_version(&mut c, 18).unwrap();
        c.execute_batch("INSERT INTO artist(id,name,name_key) VALUES(1,'Air','air');
          INSERT INTO album(id,artist_id,title,title_key,kind) VALUES (1,1,'A','a','album'),(2,1,'B','b','album');
          INSERT INTO track(id,album_id,title,artist_credit,duration_ms,song_id,isrc)
          VALUES(1,1,'Snow','Air',144040,1,'one'),(2,2,'Snow (feat. Guest)','Air',144000,1,'two');
          INSERT INTO file(track_id,path,size,mtime_ns,added_at,duration_ms) VALUES(1,'snow.flac',10,0,0,144040);").unwrap();
        migrations().to_latest(&mut c).unwrap();
        assert!(home::elsewhere(&c, 2).unwrap()[&2].unsure);
        assert!(home::songs_to_complete(&c, 2).unwrap().is_empty());
        assert_eq!(
            c.query_row(
                "SELECT count(*) FROM track WHERE song_id IS NOT NULL",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            0
        );
    }

    #[test]
    fn migrations_are_valid() {
        migrations().validate().unwrap();
    }

    #[test]
    fn an_older_library_keeps_its_albums_and_songs() {
        let mut c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "foreign_keys", false).unwrap();
        let migrations = migrations();
        migrations.to_version(&mut c, 2).unwrap();
        c.execute_batch(
            "INSERT INTO artist (id, name, name_key) VALUES (1, 'Air', 'air');
             INSERT INTO album (id, artist_id, title, title_key, kind) VALUES (2, 1, 'A', 'a', 'ep');
             INSERT INTO track (id, album_id, artist_credit, title) VALUES (3, 2, 'Air', 'T');",
        )
        .unwrap();
        migrations.to_latest(&mut c).unwrap();
        c.pragma_update(None, "foreign_keys", true).unwrap();
        let count = |sql: &str| c.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        let joined = "SELECT count(*) FROM track JOIN album ON album.id = album_id
                      JOIN artist ON artist.id = artist_id";
        assert_eq!(count(joined), 1);
        // The tables still point to each other.
        c.execute("DELETE FROM artist", []).unwrap();
        assert_eq!(count("SELECT count(*) FROM track"), 0);
    }

    #[tokio::test]
    async fn data_survives_reopening() {
        let (folder, db) = open();
        db.write(|t| t.execute(ADD, [])).await.unwrap();
        drop(db);
        let db = Db::open(&folder.path().join("data/test.db")).unwrap();
        assert_eq!(artists(&db).await, 1);
    }

    #[tokio::test]
    async fn a_failed_change_leaves_nothing_behind() {
        let (_folder, db) = open();
        let result = db
            .write(|t| {
                t.execute(ADD, [])?;
                t.execute("INSERT INTO nowhere VALUES (1)", [])
            })
            .await;
        assert!(result.is_err());
        assert_eq!(artists(&db).await, 0);
    }

    #[tokio::test]
    async fn more_writers_than_connections_all_finish() {
        let (_folder, db) = open();
        let writers: Vec<_> = (0..40)
            .map(|_| {
                let db = db.clone();
                tokio::spawn(async move { db.write(|t| t.execute(ADD, [])).await })
            })
            .collect();
        for writer in writers {
            writer.await.unwrap().unwrap();
        }
        assert_eq!(artists(&db).await, 40);
    }

    #[tokio::test]
    async fn a_panic_does_not_lose_a_connection() {
        let (_folder, db) = open();
        for _ in 0..CONNECTIONS + 1 {
            let result = db
                .read(|_| -> rusqlite::Result<()> { panic!("on purpose") })
                .await;
            assert!(matches!(result, Err(DbError::Stopped)));
        }
        assert_eq!(artists(&db).await, 0);
    }

    #[tokio::test]
    async fn an_album_family_has_one_target_edition() {
        let (_folder, db) = open();
        let result = db
            .write(|t| {
                t.execute_batch(
                    "INSERT INTO artist (id, name, name_key) VALUES (1, 'Air', 'air');
                     INSERT INTO album (id, artist_id, family_id, title, title_key, kind, is_target)
                     VALUES (1, 1, 1, 'Moon Safari', 'moon safari', 'album', 1),
                            (2, 1, 1, 'Moon Safari (Deluxe)', 'moon safari', 'album', 1);",
                )
            })
            .await;
        assert!(result.is_err());
    }
}
