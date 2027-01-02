//! One SQLite file and a small pool of connections.

mod m022;

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{Connection, Transaction, TransactionBehavior};
use rusqlite_migration::{M, Migrations};
use tokio::runtime::Handle;
use tokio::sync::Semaphore;

/// Each open connection costs memory, and more than this gains nothing here.
const CONNECTIONS: usize = 4;

fn migrations() -> Migrations<'static> {
    Migrations::new(steps())
}

/// Applied in order. Never edit one that has been released: add another.
/// `PRAGMA user_version` is the place in this list.
fn steps() -> Vec<M<'static>> {
    vec![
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
        // 020: Empty. A local experiment used this place, and a database that
        // ran it would skip a real migration here.
        M::up_with_hook("", |_: &Transaction| Ok(())),
        M::up(include_str!("migrations/021_stop_old_plans.sql")).foreign_key_check(),
        M::up_with_hook(
            include_str!("migrations/022_album_folder.sql"),
            m022::store_folders,
        )
        .foreign_key_check(),
    ]
}

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("cannot create the data folder: {0}")]
    Folder(#[from] std::io::Error),
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("cannot copy the database before updating it, so it is unchanged: {0}")]
    Copy(Box<dyn std::error::Error + Send + Sync>),
    #[error(
        "the database has a row that refers to a row that does not exist, so the database was \
         not changed. `PRAGMA foreign_key_check` lists such rows. {0}"
    )]
    Orphan(rusqlite_migration::Error),
    #[error("cannot update the database layout: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    #[error("cannot copy the database: {0}")]
    Backup(Box<dyn std::error::Error + Send + Sync>),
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
        upgrade(&mut connections[0], file)?;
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

/// Applies the new migrations, after copying a database that has data.
fn upgrade(connection: &mut Connection, file: &Path) -> Result<(), DbError> {
    let latest = steps().len();
    if user_version(connection)? == latest {
        return Ok(());
    }
    let folder = file.parent().unwrap_or(Path::new("")).join("backups");
    // Held until the migrations are done. Otherwise a second program could copy
    // the database that the first has already changed over the good copy.
    let _lock = lock_upgrade(file).map_err(|error| DbError::Copy(error.into()))?;
    let from = user_version(connection)?;
    // A newer database is refused below, and a new one has nothing to lose.
    let has_tables: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_schema WHERE type = 'table')",
        [],
        |row| row.get(0),
    )?;
    if from < latest && has_tables {
        let copy = folder.join(format!("before-schema-{from}-to-{latest}.db"));
        let unfinished = with_ending(&copy, ".unfinished");
        copy_database(connection, &unfinished, &copy).map_err(DbError::Copy)?;
        tracing::info!(file = %copy.display(), "copied the database before updating it");
    }
    migrations()
        .to_latest(connection)
        .map_err(|error| match error {
            rusqlite_migration::Error::ForeignKeyCheck(_) => DbError::Orphan(error),
            error => DbError::Migration(error),
        })?;
    Ok(())
}

fn user_version(connection: &Connection) -> rusqlite::Result<usize> {
    connection.query_row("PRAGMA user_version", [], |row| row.get(0))
}

fn lock_upgrade(database: &Path) -> io::Result<File> {
    let lock = File::create(with_ending(database, ".upgrade-lock"))?;
    lock.lock()?;
    Ok(lock)
}

fn with_ending(path: &Path, ending: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(ending);
    name.into()
}

/// Copies the database. The copy is written under the name `unfinished` first,
/// so that one with the name `copy` is complete and on the disk. It is readable
/// by those who can read the database, and nothing is left if it fails.
pub(crate) fn copy_database(
    connection: &Connection,
    unfinished: &Path,
    copy: &Path,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let folder = copy.parent().ok_or("the copy has no folder")?;
    fs::create_dir_all(folder)?;
    // A crash leaves these behind.
    remove_unfinished(unfinished)?;
    let copied = write_copy(connection, unfinished).and_then(|()| {
        fs::rename(unfinished, copy)?;
        File::open(folder)?.sync_all()?;
        Ok(())
    });
    if copied.is_err() {
        // The first error says more than a second one would.
        let _ = remove_unfinished(unfinished);
    }
    copied
}

fn write_copy(
    connection: &Connection,
    unfinished: &Path,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let database = connection.path().ok_or("the database has no file")?;
    let permissions = fs::metadata(database)?.permissions();
    // SQLite writes into an empty file, so it is never more open than this.
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(permissions.mode())
        .open(unfinished)?;
    file.set_permissions(permissions)?;
    let to = unfinished
        .to_str()
        .ok_or("the folder's name is not valid text")?;
    connection.execute("VACUUM INTO ?1", [to])?;
    file.sync_all()?;
    Ok(())
}

fn remove_unfinished(unfinished: &Path) -> io::Result<()> {
    for path in [unfinished.into(), with_ending(unfinished, "-journal")] {
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
    }
    Ok(())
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

    /// A database as an older program left it, with something in it.
    fn old_database(folder: &Path, version: usize) -> std::path::PathBuf {
        let file = folder.join("vibedigger.db");
        let mut c = Connection::open(&file).unwrap();
        c.pragma_update(None, "journal_mode", "WAL").unwrap();
        // Version 20 is what a local experiment left: 19 and tables of its own.
        migrations().to_version(&mut c, version.min(19)).unwrap();
        c.execute_batch(
            "INSERT INTO artist (id, name, name_key) VALUES (1, 'Nadia Quill', 'nadia quill');
             INSERT INTO album (id, artist_id, title, title_key, kind)
             VALUES (1, 1, 'Harbour Lights', 'harbour lights', 'album');
             INSERT INTO track (id, album_id, artist_credit, title)
             VALUES (1, 1, 'Nadia Quill', 'Pier');
             INSERT INTO file (id, track_id, path, size, mtime_ns, added_at)
             VALUES (1, 1, 't.flac', 10, 0, 0);
             INSERT INTO playlist (id, name) VALUES (1, 'Mine');
             INSERT INTO playlist_song (playlist_id, track_id, position) VALUES (1, 1, 0);",
        )
        .unwrap();
        if version == 20 {
            c.execute_batch("CREATE TABLE recording_choice (id INTEGER PRIMARY KEY)")
                .unwrap();
            c.pragma_update(None, "user_version", 20).unwrap();
        }
        file
    }

    fn one(file: &Path, sql: &str) -> i64 {
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        let c = Connection::open_with_flags(file, flags).unwrap();
        c.query_row(sql, [], |row| row.get(0)).unwrap()
    }

    fn version(file: &Path) -> i64 {
        one(file, "PRAGMA user_version")
    }

    fn copies(folder: &Path) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(folder.join("backups")) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.ends_with(".db"))
            .collect();
        names.sort();
        names
    }

    const LATEST: i64 = 22;

    #[test]
    fn older_databases_are_copied_and_then_migrated() {
        for from in [18, 19, 20] {
            let folder = tempfile::tempdir().unwrap();
            let file = old_database(folder.path(), from);
            Db::open(&file).unwrap();
            assert_eq!(version(&file), LATEST, "from {from}");
            let name = format!("before-schema-{from}-to-{LATEST}.db");
            assert_eq!(copies(folder.path()), std::slice::from_ref(&name));
            let copy = folder.path().join("backups").join(name);
            assert_eq!(version(&copy), from as i64);
            let rows = "SELECT count(*) FROM artist JOIN album ON artist_id = artist.id
                 JOIN track ON album_id = album.id JOIN file ON file.track_id = track.id
                 JOIN playlist_song ON playlist_song.track_id = track.id";
            assert_eq!(one(&copy, rows), 1, "from {from}");
            assert_eq!(one(&file, rows), 1, "from {from}");
        }
    }

    #[test]
    fn new_and_current_databases_are_not_copied() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("vibedigger.db");
        drop(Db::open(&file).unwrap());
        drop(Db::open(&file).unwrap());
        assert_eq!(version(&file), LATEST);
        assert!(copies(folder.path()).is_empty());
    }

    #[test]
    fn a_newer_database_is_refused_and_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let file = old_database(folder.path(), 19);
        let c = Connection::open(&file).unwrap();
        c.pragma_update(None, "user_version", LATEST + 1).unwrap();
        drop(c);
        assert!(Db::open(&file).is_err());
        assert_eq!(version(&file), LATEST + 1);
        assert!(copies(folder.path()).is_empty());
    }

    #[test]
    fn nothing_is_migrated_without_a_copy() {
        // The folder cannot be made, and then the copy cannot get its name.
        for blocked in ["backups", "backups/before-schema-18-to-22.db/in-the-way"] {
            let folder = tempfile::tempdir().unwrap();
            let file = old_database(folder.path(), 18);
            let blocked = folder.path().join(blocked);
            std::fs::create_dir_all(blocked.parent().unwrap()).unwrap();
            std::fs::write(&blocked, "a file").unwrap();
            assert!(Db::open(&file).is_err(), "{}", blocked.display());
            assert_eq!(version(&file), 18, "{}", blocked.display());
            assert_eq!(leftovers(folder.path()), [""; 0], "{}", blocked.display());
        }
    }

    fn leftovers(folder: &Path) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(folder.join("backups")) else {
            return Vec::new();
        };
        entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.contains("unfinished"))
            .collect()
    }

    #[test]
    fn a_copy_that_stops_halfway_leaves_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let file = old_database(folder.path(), 18);
        // Enough rows for pages of their own, and then one of these is damaged.
        let c = Connection::open(&file).unwrap();
        c.execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 2000)
             INSERT INTO setting (key, value) SELECT 'k' || i, hex(zeroblob(100)) FROM n;",
        )
        .unwrap();
        let page: usize = c
            .query_row("PRAGMA page_size", [], |row| row.get(0))
            .unwrap();
        drop(c);
        let mut bytes = std::fs::read(&file).unwrap();
        let last = bytes.len() - page;
        bytes[last..].fill(0xff);
        std::fs::write(&file, bytes).unwrap();

        assert!(Db::open(&file).is_err());
        assert_eq!(version(&file), 18);
        assert_eq!(leftovers(folder.path()), [""; 0]);
        assert!(copies(folder.path()).is_empty());
    }

    #[test]
    fn the_copy_is_as_private_as_the_database() {
        use std::os::unix::fs::PermissionsExt;
        for mode in [0o600, 0o640] {
            let folder = tempfile::tempdir().unwrap();
            let file = old_database(folder.path(), 18);
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(mode)).unwrap();
            drop(Db::open(&file).unwrap());
            let copy = folder.path().join("backups/before-schema-18-to-22.db");
            let found = std::fs::metadata(copy).unwrap().permissions().mode();
            assert_eq!(found & 0o777, mode);
        }
    }

    #[test]
    fn a_row_that_points_nowhere_is_explained() {
        let folder = tempfile::tempdir().unwrap();
        let file = old_database(folder.path(), 19);
        let c = Connection::open(&file).unwrap();
        c.pragma_update(None, "foreign_keys", false).unwrap();
        c.execute(
            "INSERT INTO playlist_song (playlist_id, track_id, position) VALUES (9, 9, 0)",
            [],
        )
        .unwrap();
        drop(c);
        let said = Db::open(&file).err().unwrap().to_string();
        for part in [
            "the database was not changed",
            "PRAGMA foreign_key_check",
            "playlist_song",
        ] {
            assert!(said.contains(part), "{said}");
        }
    }

    #[test]
    fn stopping_a_large_half_applied_plan_does_not_take_long() {
        let folder = tempfile::tempdir().unwrap();
        let file = old_database(folder.path(), 19);
        let c = Connection::open(&file).unwrap();
        c.execute_batch(
            "BEGIN;
             INSERT INTO plan (id, task, state, created_at) VALUES (1, 'rename', 'applying', 0);
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 30000)
             INSERT INTO plan_change (plan_id, file_id, path, size, mtime_ns, is_chosen)
             SELECT 1, i, i || '.flac', 1, 1, 1 FROM n;
             INSERT INTO file_op (batch, kind, from_path, to_path, state, file_id, created_at)
             SELECT 1, 'rename', 'music/' || path, 'music/new ' || path, 'done', file_id, 0
             FROM plan_change WHERE file_id <= 15000;
             COMMIT;",
        )
        .unwrap();
        drop(c);
        let started = std::time::Instant::now();
        drop(Db::open(&file).unwrap());
        let took = started.elapsed();
        assert!(took.as_secs() < 5, "{took:?}");
        let done = "SELECT count(*) FROM plan_change WHERE state = 'done'";
        assert_eq!(one(&file, done), 15_000);
        let skipped = "SELECT count(*) FROM plan_change WHERE state = 'skipped'";
        assert_eq!(one(&file, skipped), 15_000);
    }

    #[test]
    fn a_retry_and_a_later_upgrade_each_get_a_fresh_and_complete_copy() {
        let folder = tempfile::tempdir().unwrap();
        let file = old_database(folder.path(), 20);
        // A change that points nowhere makes the upgrade fail its check.
        let c = Connection::open(&file).unwrap();
        c.pragma_update(None, "foreign_keys", false).unwrap();
        c.execute(
            "INSERT INTO playlist_song (playlist_id, track_id, position) VALUES (9, 9, 0)",
            [],
        )
        .unwrap();
        assert!(Db::open(&file).is_err());
        assert_eq!(version(&file), 20);
        let copy = folder.path().join("backups/before-schema-20-to-22.db");
        assert_eq!(one(&copy, "SELECT count(*) FROM artist"), 1);

        c.execute_batch(
            "DELETE FROM playlist_song WHERE playlist_id = 9;
             INSERT INTO artist (name, name_key) VALUES ('Orla Fenn', 'orla fenn');",
        )
        .unwrap();
        // What a crash in the middle of copying leaves.
        std::fs::write(
            folder
                .path()
                .join("backups/before-schema-20-to-22.db.unfinished"),
            "half",
        )
        .unwrap();
        drop(Db::open(&file).unwrap());
        assert_eq!(version(&file), LATEST);
        assert_eq!(version(&copy), 20);
        assert_eq!(one(&copy, "SELECT count(*) FROM artist"), 2);

        // The same names once more, as after the user put the copy back.
        drop(c);
        for suffix in ["-wal", "-shm"] {
            let _ = std::fs::remove_file(folder.path().join(format!("vibedigger.db{suffix}")));
        }
        std::fs::copy(&copy, &file).unwrap();
        let c = Connection::open(&file).unwrap();
        c.execute_batch("INSERT INTO artist (name, name_key) VALUES ('Tam Roe', 'tam roe')")
            .unwrap();
        drop(c);
        drop(Db::open(&file).unwrap());
        assert_eq!(one(&copy, "SELECT count(*) FROM artist"), 3);
        assert_eq!(copies(folder.path()), ["before-schema-20-to-22.db"]);
    }

    #[test]
    fn programs_that_start_together_keep_the_copy_of_the_old_database() {
        for _ in 0..5 {
            let folder = tempfile::tempdir().unwrap();
            let file = old_database(folder.path(), 18);
            std::thread::scope(|scope| {
                let opening: Vec<_> = (0..4).map(|_| scope.spawn(|| Db::open(&file))).collect();
                for one in opening {
                    one.join().unwrap().unwrap();
                }
            });
            assert_eq!(copies(folder.path()), ["before-schema-18-to-22.db"]);
            let copy = folder.path().join("backups/before-schema-18-to-22.db");
            assert_eq!(version(&copy), 18);
        }
    }
}
