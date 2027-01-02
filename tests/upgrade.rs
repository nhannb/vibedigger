//! Upgrading a library that an older program left, on made-up files.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use common::{app, no_providers, noise};
use rusqlite::{Connection, params};
use rusqlite_migration::{M, Migrations};
use serde_json::{Value, json};
use tower::ServiceExt;
use vibedigger::db::Db;
use vibedigger::library::moves::{self, Folders};
use vibedigger::library::scan::{Progress, scan};
use vibedigger::library::tidy::{self, Task};
use vibedigger::preferences::Preferences;
use vibedigger::web::router;

/// The layout as the last release made it. These files never change again.
macro_rules! released {
    ($($name:literal),*) => {
        vec![$(M::up(include_str!(concat!("../src/db/migrations/", $name, ".sql")))),*]
    };
}

fn old_database(file: &Path) -> Connection {
    let mut c = Connection::open(file).unwrap();
    c.pragma_update(None, "foreign_keys", false).unwrap();
    Migrations::new(released![
        "001_library",
        "002_scan",
        "003_discography",
        "004_about",
        "005_downloads",
        "006_import",
        "007_tidy",
        "008_discovery",
        "009_biographies",
        "010_search_and_import",
        "011_lyrics",
        "012_torrents",
        "013_latest",
        "014_import_score",
        "015_deleted",
        "016_guest_credits",
        "017_playlists",
        "018_playlist_sync"
    ])
    .to_latest(&mut c)
    .unwrap();
    c.pragma_update(None, "foreign_keys", true).unwrap();
    c.execute_batch(
        "INSERT INTO artist (id, name, name_key) VALUES (1, 'Nadia Quill', 'nadia quill');
         INSERT INTO album (id, artist_id, title, title_key, kind, release_date)
         VALUES (1, 1, 'Harbour Lights', 'harbour lights', 'album', '1998');
         INSERT INTO track (id, album_id, artist_credit, title, number) VALUES
             (1, 1, 'Nadia Quill', 'Pier', 1), (2, 1, 'Nadia Quill', 'Buoy', 2),
             (3, 1, 'Nadia Quill', 'Gull', 3);",
    )
    .unwrap();
    c
}

fn save_preferences(c: &Connection, preferences: &Preferences) {
    c.execute(
        "INSERT INTO setting (key, value) VALUES ('preferences', ?1)",
        [serde_json::to_string(preferences).unwrap()],
    )
    .unwrap();
}

fn everything_automatic() -> Preferences {
    let mut preferences = Preferences {
        template: "{artist}/{album}/{track} {title}".into(),
        ..Preferences::default()
    };
    preferences.automatic.merge = true;
    preferences.automatic.duplicates = true;
    preferences.automatic.retag = true;
    preferences.automatic.rename = true;
    preferences.automatic.lyrics = true;
    preferences
}

struct World {
    root: tempfile::TempDir,
    folders: Folders,
}

impl World {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        for folder in ["music", "downloads"] {
            fs::create_dir(root.path().join(folder)).unwrap();
        }
        let folders = Folders {
            music: root.path().join("music"),
            downloads: root.path().join("downloads"),
            import: root.path().join("import"),
        };
        Self { root, folders }
    }

    fn database(&self) -> PathBuf {
        self.root.path().join("vibedigger.db")
    }

    fn file(&self, c: &Connection, id: i64, path: &str) {
        let full = self.folders.music.join(path);
        fs::copy(self.root.path().join("ten.mp3"), &full).unwrap();
        let details = fs::metadata(&full).unwrap();
        c.execute(
            "INSERT INTO file (id, track_id, path, size, mtime_ns, added_at)
             VALUES (?1, ?1, ?2, ?3, ?4, 1)",
            params![
                id,
                path,
                details.size(),
                details.mtime() * 1_000_000_000 + details.mtime_nsec()
            ],
        )
        .unwrap();
    }

    /// Every music file with what it holds and when it was written.
    fn music(&self) -> BTreeMap<String, (Vec<u8>, i64, i64)> {
        fs::read_dir(&self.folders.music)
            .unwrap()
            .map(|entry| {
                let path = entry.unwrap().path();
                let details = fs::metadata(&path).unwrap();
                let name = path.file_name().unwrap().to_str().unwrap().to_owned();
                let held = fs::read(&path).unwrap();
                (name, (held, details.mtime(), details.mtime_nsec()))
            })
            .collect()
    }

    /// Starts as the app does.
    async fn start(&self) -> (Db, Router) {
        let db = Db::open(&self.database()).unwrap();
        let (moved, folders) = (db.clone(), self.folders.clone());
        tokio::task::spawn_blocking(move || moves::recover(&moved, &folders).unwrap())
            .await
            .unwrap();
        db.write(tidy::recover).await.unwrap();
        let app = app(&db, self.root.path(), no_providers());
        (db, router(app))
    }
}

async fn rows(db: &Db, sql: &'static str) -> Vec<String> {
    db.read(move |c| c.prepare(sql)?.query_map([], |row| row.get(0))?.collect())
        .await
        .unwrap()
}

async fn send(router: &Router, method: &str, path: &str) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap();
    let answer = router.clone().oneshot(request).await.unwrap();
    let status = answer.status();
    let body = to_bytes(answer.into_body(), 1_000_000).await.unwrap();
    (status, serde_json::from_slice(&body).unwrap_or_default())
}

#[tokio::test]
async fn no_old_plan_can_be_applied_and_what_moved_can_still_go_back() {
    let world = World::new();
    noise(world.root.path(), "ten.mp3", &["-b:a", "128k"]);
    let c = old_database(&world.database());
    save_preferences(&c, &everything_automatic());
    // The second file moved, and the app stopped before saving that for the
    // third one.
    world.file(&c, 1, "a.mp3");
    world.file(&c, 2, "moved b.mp3");
    world.file(&c, 3, "moved c.mp3");
    c.execute("UPDATE file SET path = 'c.mp3' WHERE id = 3", [])
        .unwrap();
    c.execute_batch(
        "INSERT INTO plan (id, task, state, created_at, applied_at) VALUES
             (1, 'rename', 'ready', 1, NULL), (2, 'retag', 'making', 1, NULL),
             (3, 'rename', 'applying', 1, NULL), (4, 'merge', 'ready', 1, NULL),
             (5, 'duplicates', 'done', 1, unixepoch()), (6, 'rename', 'undone', 1, 1);
         INSERT INTO plan_change (id, plan_id, file_id, path, size, mtime_ns, to_path, is_chosen,
                                  state)
         VALUES (1, 1, 1, 'a.mp3', 1, 1, 'Old/Never.mp3', 1, 'planned'),
             (2, 2, 1, 'a.mp3', 1, 1, NULL, 1, 'planned'),
             (3, 3, 2, 'b.mp3', 1, 1, 'moved b.mp3', 1, 'done'),
             (4, 3, 3, 'c.mp3', 1, 1, 'moved c.mp3', 1, 'planned'),
             (5, 3, 1, 'a.mp3', 1, 1, 'moved a.mp3', 1, 'planned'),
             (6, 4, 1, 'a.mp3', 1, 1, 'Old/Merged.mp3', 1, 'planned'),
             (7, 5, 1, 'a.mp3', 1, 1, NULL, 1, 'done'),
             (8, 6, 1, 'a.mp3', 1, 1, 'Old/Back.mp3', 0, 'planned');
         INSERT INTO file_op (id, batch, kind, from_path, to_path, state, file_id, created_at)
         VALUES (1, 3, 'rename', 'music/b.mp3', 'music/moved b.mp3', 'done', 2, 1),
             (2, 3, 'rename', 'music/c.mp3', 'music/moved c.mp3', 'planned', 3, 1),
             (3, 4, 'rename', 'music/a.mp3', 'music/Old/Merged.mp3', 'dropped', 1, 1),
             (4, 6, 'rename', 'music/a.mp3', 'music/Old/Back.mp3', 'undone', 1, 1);",
    )
    .unwrap();
    drop(c);
    let before = world.music();

    let (db, router) = world.start().await;
    assert_eq!(
        rows(&db, "SELECT id || ' ' || state FROM plan ORDER BY id").await,
        ["3 done", "5 done", "6 undone"]
    );
    assert_eq!(
        rows(
            &db,
            "SELECT id || ' ' || state FROM plan_change ORDER BY id"
        )
        .await,
        ["3 done", "4 skipped", "5 skipped", "7 done", "8 planned"]
    );
    assert_eq!(
        rows(
            &db,
            "SELECT id || ' ' || coalesce(batch, '-') || ' ' || state FROM file_op ORDER BY id"
        )
        .await,
        ["1 3 done", "2 3 done", "3 - dropped", "4 6 undone"]
    );
    for plan in [1, 2, 3, 4] {
        let (status, _) = send(&router, "POST", &format!("/api/plans/{plan}/apply")).await;
        assert_ne!(status, StatusCode::NO_CONTENT, "plan {plan}");
    }

    // A scan, and what runs by itself after it, and then a new preview.
    let (scanned, music) = (db.clone(), world.folders.music.clone());
    tokio::task::spawn_blocking(move || {
        scan(&scanned, &music, false, &Progress::default()).unwrap();
    })
    .await
    .unwrap();
    let app = app(&db, world.root.path(), no_providers());
    app.tidy.run_automatic().await.unwrap();
    assert_eq!(world.music(), before);
    let plan = db.write(|tx| tidy::begin(tx, Task::Rename)).await.unwrap();
    let (made, folders) = (db.clone(), world.folders.clone());
    tokio::task::spawn_blocking(move || tidy::make(&made, &folders, plan, Task::Rename).unwrap())
        .await
        .unwrap();
    assert_eq!(world.music(), before);
    let stale = "SELECT to_path FROM plan_change WHERE to_path LIKE 'Old/%' AND plan_id != 6";
    assert!(rows(&db, stale).await.is_empty());

    // What moved before the upgrade goes back.
    let (undone, folders) = (db.clone(), world.folders.clone());
    let failed =
        tokio::task::spawn_blocking(move || tidy::undo(&undone, &folders, 3).unwrap()).await;
    assert_eq!(failed.unwrap(), 0);
    let names: Vec<String> = world.music().into_keys().collect();
    assert_eq!(names, ["a.mp3", "b.mp3", "c.mp3"]);
}

#[tokio::test]
async fn the_upgrade_turns_automatic_tasks_off_and_says_so_until_it_is_closed() {
    let world = World::new();
    let c = old_database(&world.database());
    let old = everything_automatic();
    save_preferences(&c, &old);
    drop(c);

    let (db, router) = world.start().await;
    let now = db.read(Preferences::load).await.unwrap();
    let mut expected = old.clone();
    expected.automatic = Default::default();
    expected.automatic.lyrics = true;
    assert_eq!(now, expected);

    let notice = || send(&router, "GET", "/api/upgrade-notice");
    assert_eq!(
        notice().await,
        (StatusCode::OK, json!({ "automatic_off": true }))
    );
    let (status, _) = send(&router, "DELETE", "/api/upgrade-notice").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        notice().await,
        (StatusCode::OK, json!({ "automatic_off": false }))
    );

    // Turned on again afterwards, they stay on.
    db.write(move |tx| old.save(tx)).await.unwrap();
    drop((db, router));
    let (db, router) = world.start().await;
    assert!(db.read(Preferences::load).await.unwrap().automatic.merge);
    let (_, body) = send(&router, "GET", "/api/upgrade-notice").await;
    assert_eq!(body, json!({ "automatic_off": false }));
}

#[tokio::test]
async fn nothing_is_said_where_nothing_was_turned_off() {
    // A new library, one that never saved settings, one with only lyrics on,
    // and one whose settings cannot be read.
    let mut lyrics = Preferences::default();
    lyrics.automatic.lyrics = true;
    let saved = [
        None,
        Some(serde_json::to_string(&lyrics).unwrap()),
        Some("{}".into()),
        Some("not settings".into()),
    ];
    for (at, value) in saved.into_iter().enumerate() {
        let world = World::new();
        let c = old_database(&world.database());
        if let Some(value) = &value {
            c.execute(
                "INSERT INTO setting (key, value) VALUES ('preferences', ?1)",
                [value],
            )
            .unwrap();
        }
        drop(c);
        let (db, router) = world.start().await;
        let (_, body) = send(&router, "GET", "/api/upgrade-notice").await;
        assert_eq!(body, json!({ "automatic_off": false }), "case {at}");
        let automatic = db.read(Preferences::load).await.unwrap().automatic;
        assert!(!automatic.merge && !automatic.rename, "case {at}");
    }
    let world = World::new();
    let (_db, router) = world.start().await;
    let (_, body) = send(&router, "GET", "/api/upgrade-notice").await;
    assert_eq!(body, json!({ "automatic_off": false }));
}
