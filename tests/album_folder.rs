//! One album, one folder, on small made-up libraries.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{Peers, app, no_providers, noise};
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::{ItemKey, TagExt};
use rusqlite::types::FromSql;
use serde_json::json;
use tower::ServiceExt;
use vibedigger::contracts::Release;
use vibedigger::db::Db;
use vibedigger::jobs::{DownloadJob, NoticeJob, Patience};
use vibedigger::library::catalogue;
use vibedigger::library::moves::Folders;
use vibedigger::library::scan::{Progress, scan};
use vibedigger::library::sheet::{Sheet, write_tags};
use vibedigger::library::tags::{self, SongTags};
use vibedigger::library::tidy::{self, Task};
use vibedigger::preferences::{Preferences, Verification};
use vibedigger::providers::Live;
use vibedigger::rules::discography::ReleaseKind;
use vibedigger::web::router;

/// Nadia Quill's album in two editions, and another album.
const LIBRARY: &str = "
    INSERT INTO artist (id, name, name_key) VALUES (1, 'Nadia Quill', 'nadia quill');
    INSERT INTO album (id, artist_id, title, title_key, kind, release_date, track_count, source,
                       source_id, songs_checked_at)
    VALUES (1, 1, 'Harbour Lights', 'harbour lights', 'album', '1998-03-01', 3, 'x', '1', 1),
           (2, 1, 'Harbour Lights (Deluxe Edition)', 'harbour lights (deluxe edition)', 'album',
            '2008-05-01', 4, 'x', '2', 1),
           (3, 1, 'Night Ferry', 'night ferry', 'album', '2001-01-01', 2, 'x', '3', 1);
    INSERT INTO track (id, album_id, artist_credit, title, number, duration_ms) VALUES
        (11, 1, 'Nadia Quill', 'Pier', 1, 10000), (12, 1, 'Nadia Quill', 'Buoy', 2, 10000),
        (13, 1, 'Nadia Quill', 'Gull', 3, 10000),
        (21, 2, 'Nadia Quill', 'Pier', 1, 10000), (22, 2, 'Nadia Quill', 'Buoy', 2, 10000),
        (23, 2, 'Nadia Quill', 'Gull', 3, 10000), (24, 2, 'Nadia Quill', 'Foghorn', 4, 10000),
        (31, 3, 'Nadia Quill', 'Wake', 1, 10000), (32, 3, 'Nadia Quill', 'Crossing', 2, 10000);";

const HOME: &str = "Nadia Quill/1998 - Harbour Lights";
const PIER: &str = "Nadia Quill/1998 - Harbour Lights/1-01 Pier.mp3";
const BUOY: &str = "Nadia Quill/1998 - Harbour Lights/1-02 Buoy.mp3";
const RELEASE: &str = "aaaaaaaa-1111-4222-8333-bbbbbbbbbbbb";

struct World {
    root: tempfile::TempDir,
    db: Db,
    folders: Folders,
}

impl World {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        for folder in ["music", "downloads", "made"] {
            fs::create_dir(root.path().join(folder)).unwrap();
        }
        noise(&root.path().join("made"), "ten.mp3", &["-b:a", "128k"]);
        let db = Db::open(&root.path().join("test.db")).unwrap();
        db.write(|tx| {
            tx.execute_batch(LIBRARY)?;
            catalogue::link_songs(tx, 1)?;
            catalogue::choose_targets(tx, 1)
        })
        .await
        .unwrap();
        let folders = Folders {
            music: root.path().join("music"),
            downloads: root.path().join("downloads"),
            import: root.path().join("import"),
        };
        Self { root, db, folders }
    }

    fn music(&self, path: &str) -> PathBuf {
        self.folders.music.join(path)
    }

    fn sound(&self) -> PathBuf {
        self.root.path().join("made/ten.mp3")
    }

    /// Puts a file with the track's tags into the folder, for a scan to find.
    async fn put(&self, path: &str, track: i64) {
        let full = self.music(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::copy(self.sound(), &full).unwrap();
        let sheet = self.db.read(move |c| Sheet::of_track(c, track)).await;
        write_tags(&full, &sheet.unwrap().unwrap(), None).unwrap();
    }

    async fn scan(&self) {
        let (db, music) = (self.db.clone(), self.folders.music.clone());
        tokio::task::spawn_blocking(move || {
            scan(&db, &music, true, &Progress::default()).unwrap();
        })
        .await
        .unwrap();
    }

    async fn run(&self, sql: &'static str) {
        self.db.write(|tx| tx.execute_batch(sql)).await.unwrap();
    }

    async fn ask<T: FromSql + Send + 'static>(&self, sql: impl Into<String>) -> T {
        let sql = sql.into();
        let answer = self
            .db
            .read(move |c| c.query_row(&sql, [], |row| row.get(0)));
        answer.await.unwrap()
    }

    /// The stored folder of the album.
    async fn folder(&self, album: i64) -> Option<String> {
        self.ask(format!(
            "SELECT (SELECT path FROM album_folder WHERE id = folder_id) FROM album
             WHERE id = {album}"
        ))
        .await
    }

    async fn plan(&self, task: Task) -> i64 {
        let plan = self.db.write(move |tx| tidy::begin(tx, task)).await;
        let plan = plan.unwrap();
        let (db, folders) = (self.db.clone(), self.folders.clone());
        tokio::task::spawn_blocking(move || tidy::make(&db, &folders, plan, task).unwrap())
            .await
            .unwrap();
        plan
    }

    async fn apply(&self, plan: i64) {
        let is_ready = self.db.write(move |tx| tidy::start_applying(tx, plan));
        assert!(is_ready.await.unwrap());
        let (db, folders) = (self.db.clone(), self.folders.clone());
        tokio::task::spawn_blocking(move || tidy::apply(&db, &folders, plan).unwrap())
            .await
            .unwrap();
    }

    async fn undo(&self, plan: i64) -> usize {
        let (db, folders) = (self.db.clone(), self.folders.clone());
        tokio::task::spawn_blocking(move || tidy::undo(&db, &folders, plan).unwrap())
            .await
            .unwrap()
    }

    /// The listed changes: from, to, whether chosen and the note.
    async fn changes(&self, plan: i64) -> Vec<(String, String, bool, String)> {
        self.db
            .read(move |c| {
                c.prepare(
                    "SELECT path, coalesce(to_path, tags, ''), is_chosen, coalesce(note, '')
                     FROM plan_change WHERE plan_id = ?1 ORDER BY path",
                )?
                .query_map([plan], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
            })
            .await
            .unwrap()
    }

    /// Every file of the music folder.
    fn files(&self) -> Vec<String> {
        let mut found = Vec::new();
        let mut open = vec![self.folders.music.clone()];
        while let Some(folder) = open.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    open.push(path);
                } else {
                    let path = path.strip_prefix(&self.folders.music).unwrap();
                    found.push(path.to_str().unwrap().to_owned());
                }
            }
        }
        found.sort();
        found
    }

    fn tags(&self, path: &str) -> SongTags {
        tags::read(&self.music(path)).unwrap().1
    }

    fn year(&self, path: &str) -> String {
        self.tags(path)
            .date
            .unwrap_or_default()
            .chars()
            .take(4)
            .collect()
    }

    async fn set_template(&self, template: &'static str) {
        self.db
            .write(move |tx| {
                let mut preferences = Preferences::load(tx)?;
                preferences.template = template.into();
                preferences.save(tx)
            })
            .await
            .unwrap();
    }

    /// Two songs of the album in its folder, as a scan found them.
    async fn with_two_songs(self) -> Self {
        self.put(PIER, 11).await;
        self.put(BUOY, 12).await;
        self.scan().await;
        self
    }

    /// Downloads the track from somebody, and answers where it went.
    async fn download(&self, track: i64) -> String {
        self.db
            .write(|tx| {
                let mut preferences = Preferences::load(tx)?;
                preferences.verification = Verification::Permissive;
                preferences.lyrics = false;
                preferences.save(tx)
            })
            .await
            .unwrap();
        let title: String = self
            .ask(format!("SELECT title FROM track WHERE id = {track}"))
            .await;
        let peers = Peers::new(&self.folders.downloads);
        peers.share(
            "ann",
            &format!(r"music\Nadia Quill\{title}.mp3"),
            &self.sound(),
        );
        let mut providers = no_providers();
        providers.sharing = Live::new(peers);
        let quick = Duration::from_millis(10);
        let patience = Patience {
            poll: quick,
            outage: quick,
            ..Patience::default()
        };
        let notices = NoticeJob::new(self.db.clone(), None);
        let job = DownloadJob::new(
            self.db.clone(),
            self.folders.clone(),
            providers,
            notices,
            patience,
        );
        let running = tokio::spawn(Arc::clone(&job).run());
        let id = job.search(track).await.unwrap();
        self.until(format!(
            "SELECT state = 'choosing' FROM download WHERE id = {id}"
        ))
        .await;
        job.pick(id, 0).await.unwrap();
        self.until(format!(
            "SELECT state IN ('done', 'quarantined', 'failed') FROM download WHERE id = {id}"
        ))
        .await;
        running.abort();
        let state: String = self
            .ask(format!("SELECT state FROM download WHERE id = {id}"))
            .await;
        assert_eq!(state, "done");
        self.ask(format!(
            "SELECT path FROM file WHERE track_id =
                 (SELECT track_id FROM download WHERE id = {id})"
        ))
        .await
    }

    async fn until(&self, sql: String) {
        for _ in 0..600 {
            if self.ask::<bool>(sql.clone()).await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("never true: {sql}");
    }

    fn router(&self) -> Router {
        router(app(&self.db, self.root.path(), no_providers()))
    }
}

fn set_release(file: &Path, id: Option<&str>) {
    let mut tagged = lofty::read_from_path(file).unwrap();
    let tag = tagged.primary_tag_mut().unwrap();
    match id {
        Some(id) => {
            tag.insert_text(ItemKey::MusicBrainzReleaseId, id.into());
        }
        None => tag.remove_key(ItemKey::MusicBrainzReleaseId),
    }
    tag.save_to_path(file, WriteOptions::default()).unwrap();
    assert!(!tagged.properties().duration().is_zero());
}

// Where the folder is stored.

#[tokio::test]
async fn an_albums_first_files_store_its_folder() {
    let world = World::new().await.with_two_songs().await;
    assert_eq!(world.folder(1).await.as_deref(), Some(HOME));
    assert_eq!(world.folder(2).await, None);
}

#[tokio::test]
async fn disc_folders_store_the_folder_above() {
    for (template, one, two) in [
        (None, "Quill/Lights/CD 1/a.mp3", "Quill/Lights/Disc 2/b.mp3"),
        (
            Some("{artist}/{album}/Part {disc}/{track} {title}"),
            "Quill/Lights/Part 1/a.mp3",
            "Quill/Lights/Part 1/b.mp3",
        ),
    ] {
        let world = World::new().await;
        if let Some(template) = template {
            world.set_template(template).await;
        }
        world.put(one, 11).await;
        world.put(two, 12).await;
        world.scan().await;
        assert_eq!(
            world.folder(1).await.as_deref(),
            Some("Quill/Lights"),
            "{one}"
        );
    }
}

#[tokio::test]
async fn the_music_folder_and_a_shared_folder_are_not_stored() {
    let world = World::new().await;
    world.put("a.mp3", 11).await;
    world.put("Singles/b.mp3", 12).await;
    world.put("Singles/c.mp3", 31).await;
    world.scan().await;
    assert_eq!(world.folder(3).await, None);
    assert_eq!(world.folder(1).await, None);

    // A later song of another album does not remove a stored folder.
    let world = World::new().await.with_two_songs().await;
    world.put(&format!("{HOME}/wake.mp3"), 31).await;
    world.scan().await;
    assert_eq!(world.folder(1).await.as_deref(), Some(HOME));
    assert_eq!(world.folder(3).await, None);
}

#[tokio::test]
async fn a_folder_that_the_user_moved_is_stored_again() {
    let world = World::new().await.with_two_songs().await;
    fs::create_dir_all(world.music("Elsewhere")).unwrap();
    fs::rename(world.music(HOME), world.music("Elsewhere/Lights")).unwrap();
    world.scan().await;
    assert_eq!(world.folder(1).await.as_deref(), Some("Elsewhere/Lights"));

    // Not for a part of the songs.
    fs::rename(
        world.music("Elsewhere/Lights/1-01 Pier.mp3"),
        world.music("pier.mp3"),
    )
    .unwrap();
    world.scan().await;
    assert_eq!(world.folder(1).await.as_deref(), Some("Elsewhere/Lights"));
}

// What a new file gets.

#[tokio::test(flavor = "multi_thread")]
async fn a_download_keeps_the_folder_year_and_release_of_its_neighbours() {
    let world = World::new().await.with_two_songs().await;
    set_release(&world.music(PIER), Some(RELEASE));
    set_release(&world.music(BUOY), Some(RELEASE));
    world.scan().await;
    world
        .run("UPDATE album SET release_date = '1999-01-01' WHERE id = 1")
        .await;
    let path = world.download(13).await;
    assert_eq!(path, format!("{HOME}/1-03 Gull.mp3"));
    assert_eq!(world.year(&path), "1998");
    assert_eq!(world.tags(&path).release_mbid.as_deref(), Some(RELEASE));
    assert_eq!(world.year(PIER), "1998");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_takes_no_release_id_where_its_neighbours_have_none() {
    let world = World::new().await.with_two_songs().await;
    let path = world.download(13).await;
    assert_eq!(world.tags(&path).release_mbid, None);
    assert_eq!(path, format!("{HOME}/1-03 Gull.mp3"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_goes_where_most_of_a_split_album_is() {
    let world = World::new().await;
    world.put("old/a/1.mp3", 11).await;
    world.put("old/a/2.mp3", 12).await;
    world.put("old/b/3.mp3", 11).await;
    world.scan().await;
    world.run("UPDATE album SET folder_id = NULL").await;
    let path = world.download(13).await;
    assert_eq!(path, "old/a/1-03 Gull.mp3");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_album_without_files_borrows_its_sisters_folder_and_tags() {
    let world = World::new().await.with_two_songs().await;
    world
        .run("UPDATE album SET edition_locked = 1 WHERE id = 2;")
        .await;
    world
        .db
        .write(|tx| catalogue::choose_targets(tx, 1))
        .await
        .unwrap();
    let path = world.download(24).await;
    assert_eq!(path, format!("{HOME}/1-04 Foghorn.mp3"));
    let tags = world.tags(&path);
    assert_eq!(tags.album.as_deref(), Some("Harbour Lights"));
    assert_eq!(world.year(&path), "1998");
    assert_eq!(world.folder(2).await.as_deref(), Some(HOME));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_album_that_keeps_copies_does_not_borrow() {
    let world = World::new().await.with_two_songs().await;
    world
        .run("UPDATE album SET allow_copies = 1 WHERE id = 2")
        .await;
    let path = world.download(24).await;
    assert_eq!(
        path,
        "Nadia Quill/2008 - Harbour Lights (Deluxe Edition)/1-04 Foghorn.mp3"
    );
}

#[tokio::test]
async fn a_retag_elsewhere_that_every_file_agrees_on_is_taken_over() {
    let world = World::new().await.with_two_songs().await;
    // The values are read when they are needed.
    let stale = world.plan(Task::Rename).await;
    assert!(world.changes(stale).await.is_empty());
    let year = "SELECT year FROM album_folder";
    assert_eq!(world.ask::<String>(year).await, "1998");

    let retag = |path: &str| {
        let mut tagged = lofty::read_from_path(world.music(path)).unwrap();
        let tag = tagged.primary_tag_mut().unwrap();
        tag.insert_text(ItemKey::RecordingDate, "2001".into());
        tag.save_to_path(world.music(path), WriteOptions::default())
            .unwrap();
    };
    retag(PIER);
    world.scan().await;
    assert_eq!(world.ask::<String>(year).await, "1998");
    retag(BUOY);
    world.scan().await;
    assert_eq!(world.ask::<String>(year).await, "2001");
}

// Nothing moves by itself.

#[tokio::test]
async fn a_deluxe_edition_and_a_refresh_move_nothing() {
    let world = World::new().await.with_two_songs().await;
    let before = world.files();
    let release = |id: &str, title: &str, date: &str, tracks| Release {
        source: "x".into(),
        id: id.into(),
        title: title.into(),
        kind: ReleaseKind::Album,
        date: Some(date.into()),
        tracks: Some(tracks),
        explicit: Default::default(),
        cover_url: None,
        also: Vec::new(),
    };
    world
        .db
        .write(move |tx| {
            catalogue::store_releases(
                tx,
                1,
                &[
                    release("1", "Harbour Lights", "1999-01-01", 3),
                    release("2", "Harbour Lights (Deluxe Edition)", "2008-05-01", 4),
                    release("3", "Night Ferry", "2001-01-01", 2),
                ],
                &[],
            )
        })
        .await
        .unwrap();
    world.scan().await;
    assert_eq!(world.files(), before);
    assert_eq!(world.folder(1).await.as_deref(), Some(HOME));
    // The owned edition stays the one to complete, though the other has more.
    assert!(
        world
            .ask::<bool>("SELECT is_target FROM album WHERE id = 1")
            .await
    );
    let rename = world.plan(Task::Rename).await;
    assert!(world.changes(rename).await.is_empty());
}

#[tokio::test]
async fn the_edition_with_files_stays_until_the_user_switches() {
    let world = World::new().await.with_two_songs().await;
    let target = "SELECT id FROM album WHERE is_target = 1 AND family_id = 1";
    let choose = || world.db.write(|tx| catalogue::choose_targets(tx, 1));
    choose().await.unwrap();
    assert_eq!(world.ask::<i64>(target).await, 1);
    // The listed member with the most files.
    for (path, track) in [("d/1.mp3", 21), ("d/2.mp3", 22), ("d/3.mp3", 23)] {
        world.put(path, track).await;
    }
    world.scan().await;
    assert_eq!(world.ask::<i64>(target).await, 2);
    // Unless the user says otherwise.
    world
        .run("UPDATE album SET edition_locked = 1 WHERE id = 1")
        .await;
    choose().await.unwrap();
    assert_eq!(world.ask::<i64>(target).await, 1);
    // An album that no service lists does not take the place of one that is.
    world
        .run(
            "UPDATE album SET edition_locked = 0;
             UPDATE album SET source = NULL, source_id = NULL WHERE id = 2;",
        )
        .await;
    choose().await.unwrap();
    assert_eq!(world.ask::<i64>(target).await, 1);
}

// Rename.

#[tokio::test]
async fn a_rename_moves_the_whole_folder_with_its_stored_values() {
    let world = World::new().await.with_two_songs().await;
    // The service's new year alone moves nothing.
    world
        .run("UPDATE album SET release_date = '1999-01-01' WHERE id = 1")
        .await;
    assert!(
        world
            .changes(world.plan(Task::Rename).await)
            .await
            .is_empty()
    );

    world
        .set_template("{artist}/{album} ({year})/{track} {title}")
        .await;
    let before = world.files();
    let plan = world.plan(Task::Rename).await;
    let moved = "Nadia Quill/Harbour Lights (1998)";
    let listed = world.changes(plan).await;
    assert_eq!(listed[0].1, format!("{moved}/01 Pier.mp3"));
    assert_eq!(listed[1].1, format!("{moved}/02 Buoy.mp3"));

    // The folder is ticked and unticked as one.
    let router = world.router();
    let first: i64 = world
        .ask(format!(
            "SELECT min(id) FROM plan_change WHERE plan_id = {plan}"
        ))
        .await;
    let chosen = "SELECT sum(is_chosen) FROM plan_change";
    for (choose, left) in [(false, 0), (true, 2)] {
        let body = json!({ "chosen": choose, "changes": [first] });
        let request = Request::put(format!("/api/plans/{plan}/chosen"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let status = router.clone().oneshot(request).await.unwrap().status();
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(world.ask::<i64>(chosen).await, left);
    }

    world.apply(plan).await;
    assert_eq!(world.folder(1).await.as_deref(), Some(moved));
    assert_eq!(world.undo(plan).await, 0);
    assert_eq!(world.files(), before);
    assert_eq!(world.folder(1).await.as_deref(), Some(HOME));
}

#[tokio::test]
async fn an_automatic_rename_keeps_the_stored_folder() {
    let world = World::new().await.with_two_songs().await;
    let cover = format!("{HOME}/cover.jpg");
    fs::write(world.music(&cover), "cover").unwrap();
    world
        .set_template("{artist}/{album} ({year})/{track} {title}")
        .await;
    world
        .db
        .write(|tx| {
            let mut preferences = Preferences::load(tx)?;
            preferences.automatic.rename = true;
            preferences.save(tx)
        })
        .await
        .unwrap();
    app(&world.db, world.root.path(), no_providers())
        .tidy
        .run_automatic()
        .await
        .unwrap();
    assert_eq!(
        world.files(),
        [
            format!("{HOME}/01 Pier.mp3"),
            format!("{HOME}/02 Buoy.mp3"),
            cover
        ]
    );
    assert_eq!(world.folder(1).await.as_deref(), Some(HOME));
}

#[tokio::test]
async fn a_taken_name_leaves_the_folder_unticked_and_gets_no_number() {
    let world = World::new().await.with_two_songs().await;
    world.set_template("{artist}/{album}/{track} {title}").await;
    let taken = "Nadia Quill/Harbour Lights/01 Pier.mp3";
    fs::create_dir_all(world.music("Nadia Quill/Harbour Lights")).unwrap();
    fs::write(world.music(taken), "in the way").unwrap();
    let plan = world.plan(Task::Rename).await;
    for (from, to, chosen, note) in world.changes(plan).await {
        assert!(!chosen, "{from}");
        assert!(!to.contains("(2)"), "{to}");
        assert!(!note.is_empty(), "{from}");
    }
    // Ticking does not get past it.
    let request = Request::put(format!("/api/plans/{plan}/chosen"))
        .header("content-type", "application/json")
        .body(Body::from(json!({ "chosen": true }).to_string()))
        .unwrap();
    world.router().oneshot(request).await.unwrap();
    let chosen = "SELECT sum(is_chosen) FROM plan_change";
    assert_eq!(world.ask::<i64>(chosen).await, 0);
}

#[tokio::test]
async fn pictures_go_along_when_every_song_leaves_and_come_back() {
    let world = World::new().await.with_two_songs().await;
    fs::create_dir_all(world.music(&format!("{HOME}/Scans"))).unwrap();
    for name in ["cover.jpg", "Scans/booklet.png", "notes.txt"] {
        fs::write(world.music(&format!("{HOME}/{name}")), name).unwrap();
    }
    world.set_template("{artist}/{album}/{track} {title}").await;
    let before = world.files();
    let plan = world.plan(Task::Rename).await;
    world.apply(plan).await;
    let moved = "Nadia Quill/Harbour Lights";
    assert_eq!(
        world.files(),
        [
            format!("{HOME}/notes.txt"),
            format!("{moved}/01 Pier.mp3"),
            format!("{moved}/02 Buoy.mp3"),
            format!("{moved}/Scans/booklet.png"),
            format!("{moved}/cover.jpg"),
        ]
    );
    let kinds = "SELECT count(*) FROM plan_change WHERE kind = 'picture'";
    assert_eq!(world.ask::<i64>(kinds).await, 2);
    assert_eq!(world.undo(plan).await, 0);
    assert_eq!(world.files(), before);
}

#[tokio::test]
async fn pictures_stay_while_a_song_stays() {
    let world = World::new().await.with_two_songs().await;
    fs::write(world.music(&format!("{HOME}/cover.jpg")), "cover").unwrap();
    world.set_template("{artist}/{album}/{track} {title}").await;
    let plan = world.plan(Task::Rename).await;
    // One song arrived after the list was made.
    fs::copy(world.sound(), world.music(&format!("{HOME}/late.mp3"))).unwrap();
    world.apply(plan).await;
    assert!(world.music(&format!("{HOME}/cover.jpg")).is_file());
}

// Correct tags.

#[tokio::test]
async fn correct_tags_offers_the_whole_folder_and_changes_its_values() {
    let world = World::new().await.with_two_songs().await;
    world
        .run("UPDATE album SET release_date = '1999-01-01' WHERE id = 1")
        .await;
    let plan = world.plan(Task::Retag).await;
    let listed = world.changes(plan).await;
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|(_, tags, ..)| tags.contains("1999")));
    world.apply(plan).await;
    assert_eq!(world.year(PIER), "1999");
    let year = "SELECT year FROM album_folder";
    assert_eq!(world.ask::<String>(year).await, "1999");
}

#[tokio::test]
async fn another_albums_file_in_a_stored_folder_is_reported_and_left_alone() {
    let world = World::new().await.with_two_songs().await;
    let stray = format!("{HOME}/wake.mp3");
    world.put(&stray, 31).await;
    world.scan().await;
    world
        .run("UPDATE album SET release_date = '2002-01-01' WHERE id = 3")
        .await;
    let before = fs::read(world.music(&stray)).unwrap();
    let plan = world.plan(Task::Retag).await;
    let listed = world.changes(plan).await;
    assert_eq!(listed.len(), 1, "{listed:?}");
    let (path, tags, chosen, note) = &listed[0];
    assert_eq!((path, tags.as_str(), *chosen), (&stray, "", false));
    assert!(note.contains("another album"), "{note}");
    assert_eq!(fs::read(world.music(&stray)).unwrap(), before);
    assert_eq!(world.folder(1).await.as_deref(), Some(HOME));
}

/// A database of the last release.
fn at_version_21(file: &Path) -> rusqlite::Connection {
    let mut c = rusqlite::Connection::open(file).unwrap();
    macro_rules! released {
        ($($name:literal),*) => {
            vec![$(rusqlite_migration::M::up(
                include_str!(concat!("../src/db/migrations/", $name, ".sql")))),*]
        };
    }
    c.pragma_update(None, "foreign_keys", false).unwrap();
    rusqlite_migration::Migrations::new(released![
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
    // Nothing but data changed since then, so this is the last release.
    c.pragma_update(None, "user_version", 21).unwrap();
    c
}

// The upgrade.

#[tokio::test]
async fn the_upgrade_stores_only_folders_that_hold_one_album() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("vibedigger.db");
    let c = at_version_21(&file);
    c.execute_batch(LIBRARY).unwrap();
    c.execute_batch(
        "INSERT INTO album (id, artist_id, title, title_key, kind) VALUES
             (4, 1, 'Split', 'split', 'album'), (5, 1, 'Discs', 'discs', 'album'),
             (6, 1, 'Loose', 'loose', 'album');
         INSERT INTO track (id, album_id, artist_credit, title) VALUES
             (41, 4, 'Nadia Quill', 'A'), (42, 4, 'Nadia Quill', 'B'),
             (51, 5, 'Nadia Quill', 'A'), (52, 5, 'Nadia Quill', 'B'), (61, 6, 'Nadia Quill', 'A');
         INSERT INTO file (track_id, path, size, mtime_ns, added_at) VALUES
             (11, 'One/a.flac', 1, 1, 1), (12, 'One/b.flac', 1, 1, 1),
             (31, 'Shared/a.flac', 1, 1, 1), (41, 'Split/x/a.flac', 1, 1, 1),
             (42, 'Split/y/b.flac', 1, 1, 1), (51, 'Discs/CD1/a.flac', 1, 1, 1),
             (52, 'Discs/cd 2/b.flac', 1, 1, 1), (61, 'root.flac', 1, 1, 1),
             (24, 'Shared/b.flac', 1, 1, 1);",
    )
    .unwrap();
    drop(c);
    let db = Db::open(&file).unwrap();
    let stored: BTreeMap<i64, String> = db
        .read(|c| {
            c.prepare(
                "SELECT album.id, path FROM album JOIN album_folder ON folder_id = album_folder.id",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect()
        })
        .await
        .unwrap();
    assert_eq!(
        stored,
        BTreeMap::from([(1, "One".to_owned()), (5, "Discs".to_owned())])
    );
}

#[tokio::test]
async fn editions_in_one_folder_share_it() {
    let world = World::new().await;
    world.put("H/a.mp3", 11).await;
    world.put("H/b.mp3", 24).await;
    world.scan().await;
    assert_eq!(world.folder(1).await.as_deref(), Some("H"));
    assert_eq!(world.folder(2).await.as_deref(), Some("H"));
    let rows: i64 = world.ask("SELECT count(*) FROM album_folder").await;
    assert_eq!(rows, 1);
}

// One folder never holds two albums.

/// Adds an album of Nadia Quill's with songs 1 and 2, on its own.
fn another(id: i64, title: &str, date: &str) -> String {
    let (one, two) = (id * 10 + 1, id * 10 + 2);
    format!(
        "INSERT INTO album (id, artist_id, title, title_key, kind, release_date, track_count,
                            source, source_id, songs_checked_at)
         VALUES ({id}, 1, '{title}', 'key {id}', 'album', '{date}', 2, 'x', '{id}', 1);
         INSERT INTO track (id, album_id, artist_credit, title, number, duration_ms) VALUES
             ({one}, {id}, 'Nadia Quill', 'Lone', 1, 10000),
             ({two}, {id}, 'Nadia Quill', 'Wolf', 2, 10000);"
    )
}

impl World {
    async fn add(&self, sql: String) {
        self.db
            .write(move |tx| tx.execute_batch(&sql))
            .await
            .unwrap();
    }

    async fn blocked(&self, plan: i64) -> Vec<(String, String, bool)> {
        self.changes(plan)
            .await
            .into_iter()
            .map(|(from, _, chosen, note)| (from, note, chosen))
            .collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_does_not_join_another_albums_folder() {
    let world = World::new().await.with_two_songs().await;
    // A single with the name and year of the album, so the template gives both
    // the same folder.
    world.add(another(4, "Harbour Lights", "1998-06-01")).await;
    let path = world.download(41).await;
    assert_eq!(path, format!("{HOME} (2)/1-01 Lone.mp3"));
    assert_eq!(world.folder(4).await, Some(format!("{HOME} (2)")));
    // The number is the folder's name from now on.
    assert!(
        world
            .changes(world.plan(Task::Rename).await)
            .await
            .is_empty()
    );
}

#[tokio::test]
async fn a_rename_does_not_join_another_albums_folder() {
    // What the disk would take for one name: "?" becomes "_", letters of
    // either case, and the two ways to write an accent.
    for (stored, split) in [
        ("What_", "What?"),
        ("what_", "What?"),
        ("Caf\u{e9}_", "CAFE\u{301}?"),
    ] {
        let world = World::new().await;
        world.add(another(5, stored, "2005-01-01")).await;
        world.add(another(6, split, "2005-01-01")).await;
        let home = format!("Nadia Quill/2005 - {stored}");
        world.put(&format!("{home}/1-01 Lone.mp3"), 51).await;
        world.put("x/a.mp3", 61).await;
        world.put("y/b.mp3", 62).await;
        world.scan().await;
        for (from, note, chosen) in world.blocked(world.plan(Task::Rename).await).await {
            assert!(!chosen, "{stored}: {from}");
            assert!(note.contains("Another album"), "{stored}: {note}");
        }
        world
            .db
            .write(|tx| {
                let mut preferences = Preferences::load(tx)?;
                preferences.automatic.rename = true;
                preferences.save(tx)
            })
            .await
            .unwrap();
        let before = world.files();
        app(&world.db, world.root.path(), no_providers())
            .tidy
            .run_automatic()
            .await
            .unwrap();
        assert_eq!(world.files(), before, "{stored}");
    }
}

#[tokio::test]
async fn a_folder_taken_after_the_list_was_made_is_not_joined() {
    let world = World::new().await;
    world.add(another(5, "What_", "2005-01-01")).await;
    world.add(another(6, "What?", "2005-01-01")).await;
    world.put("x/a.mp3", 61).await;
    world.put("y/b.mp3", 62).await;
    world.scan().await;
    let plan = world.plan(Task::Rename).await;
    world.put("Nadia Quill/2005 - What_/other.mp3", 51).await;
    world.scan().await;
    world.apply(plan).await;
    assert!(world.music("x/a.mp3").is_file() && world.music("y/b.mp3").is_file());
}

#[tokio::test]
async fn a_template_without_album_folders_works_as_before() {
    let world = World::new().await.with_two_songs().await;
    world
        .put("Nadia Quill/2001 - Night Ferry/1-01 Wake.mp3", 31)
        .await;
    world.scan().await;
    world
        .set_template("{artist}/{album} - {track} {title}")
        .await;
    let plan = world.plan(Task::Rename).await;
    for (from, _, chosen, note) in world.changes(plan).await {
        assert!(chosen, "{from}: {note}");
    }
    world.apply(plan).await;
    let all = [
        "Nadia Quill/Harbour Lights - 01 Pier.mp3",
        "Nadia Quill/Harbour Lights - 02 Buoy.mp3",
        "Nadia Quill/Night Ferry - 01 Wake.mp3",
    ];
    assert_eq!(world.files(), all);
    // The artist's folder is not an album's, and nothing is foreign there.
    world.scan().await;
    assert_eq!((world.folder(1).await, world.folder(3).await), (None, None));
    assert!(
        world
            .changes(world.plan(Task::Retag).await)
            .await
            .is_empty()
    );
    assert!(
        world
            .changes(world.plan(Task::Rename).await)
            .await
            .is_empty()
    );
    // Undo gives the albums their folders again.
    assert_eq!(world.undo(plan).await, 0);
    assert_eq!(world.folder(1).await.as_deref(), Some(HOME));
}

#[tokio::test]
async fn an_album_below_an_artists_stored_folder_is_not_foreign() {
    let world = World::new().await;
    world.put("Nadia Quill/loose.mp3", 11).await;
    world.scan().await;
    assert_eq!(world.folder(1).await.as_deref(), Some("Nadia Quill"));
    world.put("Nadia Quill/Ferry/a.mp3", 31).await;
    world.put("Nadia Quill/Ferry/more/b.mp3", 32).await;
    world.scan().await;
    for (from, _, _, note) in world.changes(world.plan(Task::Retag).await).await {
        assert!(!note.contains("another album"), "{from}");
    }
}

#[tokio::test]
async fn a_move_into_a_subfolder_is_stored() {
    let world = World::new().await;
    world.put("Nadia Quill/a.mp3", 11).await;
    world.scan().await;
    fs::create_dir_all(world.music("Nadia Quill/Harbour")).unwrap();
    fs::rename(
        world.music("Nadia Quill/a.mp3"),
        world.music("Nadia Quill/Harbour/a.mp3"),
    )
    .unwrap();
    world.scan().await;
    assert_eq!(
        world.folder(1).await.as_deref(),
        Some("Nadia Quill/Harbour")
    );
}

#[tokio::test]
async fn an_undo_that_fails_leaves_the_folder_where_the_files_are() {
    let world = World::new().await;
    world.put("Nadia Quill/a.mp3", 11).await;
    world.put("Nadia Quill/b.mp3", 12).await;
    world.scan().await;
    let plan = world.plan(Task::Rename).await;
    world.apply(plan).await;
    assert_eq!(world.folder(1).await.as_deref(), Some(HOME));
    // Something else has both old names now.
    for name in ["Nadia Quill/a.mp3", "Nadia Quill/b.mp3"] {
        fs::write(world.music(name), "in the way").unwrap();
    }
    assert_eq!(world.undo(plan).await, 2);
    assert_eq!(world.folder(1).await.as_deref(), Some(HOME));
}

#[tokio::test]
async fn a_rename_that_a_crash_cut_short_still_takes_the_folder_along() {
    let world = World::new().await;
    world.put(PIER, 11).await;
    world.scan().await;
    world.set_template("{artist}/{album}/{track} {title}").await;
    let plan = world.plan(Task::Rename).await;
    world.apply(plan).await;
    // As if it stopped between the move and the end.
    world
        .run(
            "UPDATE plan SET state = 'applying';
             UPDATE plan_change SET state = 'planned';
             UPDATE album_folder SET path = 'Nadia Quill/1998 - Harbour Lights';",
        )
        .await;
    world.db.write(tidy::recover).await.unwrap();
    assert_eq!(
        world.folder(1).await.as_deref(),
        Some("Nadia Quill/Harbour Lights")
    );
}

#[tokio::test]
async fn a_folder_with_a_song_that_cannot_be_read_is_left_unticked() {
    let world = World::new().await.with_two_songs().await;
    fs::write(world.music(&format!("{HOME}/broken.mp3")), "not music").unwrap();
    world.scan().await;
    world.set_template("{artist}/{album}/{track} {title}").await;
    let listed = world.blocked(world.plan(Task::Rename).await).await;
    assert_eq!(listed.len(), 2);
    for (from, note, chosen) in listed {
        assert!(!chosen, "{from}");
        assert!(note.contains("cannot be read"), "{note}");
    }
}

#[tokio::test]
async fn files_without_a_year_keep_the_year_of_their_folder() {
    let world = World::new().await.with_two_songs().await;
    for path in [PIER, BUOY] {
        let mut tagged = lofty::read_from_path(world.music(path)).unwrap();
        let tag = tagged.primary_tag_mut().unwrap();
        for key in [ItemKey::RecordingDate, ItemKey::ReleaseDate, ItemKey::Year] {
            tag.remove_key(key);
        }
        tag.save_to_path(world.music(path), WriteOptions::default())
            .unwrap();
    }
    world.scan().await;
    assert!(
        world
            .changes(world.plan(Task::Rename).await)
            .await
            .is_empty()
    );
    world
        .set_template("{artist}/{album} ({year})/{track} {title}")
        .await;
    let listed = world.changes(world.plan(Task::Rename).await).await;
    assert_eq!(listed[0].1, "Nadia Quill/Harbour Lights (1998)/01 Pier.mp3");
}

#[tokio::test]
async fn the_upgrade_stops_plans_made_before_it_and_automatic_correct_tags() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("vibedigger.db");
    let c = at_version_21(&file);
    c.execute_batch(LIBRARY).unwrap();
    c.execute_batch(
        r#"INSERT INTO setting (key, value)
           VALUES ('preferences', '{"automatic":{"retag":true,"lyrics":true}}');
           INSERT INTO plan (id, task, state, created_at) VALUES (1, 'rename', 'ready', 0);
           INSERT INTO plan_change (plan_id, file_id, path, size, mtime_ns, is_chosen)
           VALUES (1, 1, 'a.flac', 1, 1, 1);"#,
    )
    .unwrap();
    drop(c);
    let db = Db::open(&file).unwrap();
    let left: (i64, bool, bool, i64) = db
        .read(|c| {
            c.query_row(
                "SELECT (SELECT count(*) FROM plan) + (SELECT count(*) FROM plan_change),
                     value ->> '$.automatic.retag', value ->> '$.automatic.lyrics',
                     (SELECT count(*) FROM setting WHERE key = 'notice.automatic_off')
                 FROM setting WHERE key = 'preferences'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
        })
        .await
        .unwrap();
    assert_eq!(left, (0, false, true, 1));
}
