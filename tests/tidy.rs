//! The library tasks, on small made-up folders.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use common::{app, no_providers, noise};
use vibedigger::contracts::LibraryPath;
use vibedigger::db::Db;
use vibedigger::library::moves::{self, Folders};
use vibedigger::library::scan::{Progress, look_at, scan};
use vibedigger::library::sheet::{Sheet, write_tags};
use vibedigger::library::tidy::{self, Task};
use vibedigger::library::{catalogue, index};

/// Air's album in two editions, a single that shares its song, and an album
/// that no provider lists.
const LIBRARY: &str = "
    INSERT INTO artist (id, name, name_key) VALUES (1, 'Air', 'air');
    INSERT INTO album (id, artist_id, title, title_key, kind, release_date, track_count, source,
                       source_id, songs_checked_at)
    VALUES (1, 1, 'Moon Safari', 'moon safari', 'album', '1998-01-16', 2, 'x', '1', 1),
           (2, 1, 'Moon Safari (Deluxe Edition)', 'moon safari (deluxe edition)', 'album',
            '2008', 3, 'x', '2', 1),
           (3, 1, 'Sexy Boy', 'sexy boy', 'single', '1998', 1, 'x', '3', 1),
           (4, 1, 'Demos', 'demos', 'album', '1990', NULL, NULL, NULL, NULL);
    INSERT INTO track (id, album_id, artist_credit, title, number, duration_ms) VALUES
        (11, 1, 'Air', 'La femme d''argent', 1, 10000), (12, 1, 'Air', 'Sexy Boy', 2, 10000),
        (21, 2, 'Air', 'La femme d''argent', 1, 10000), (22, 2, 'Air', 'Sexy Boy', 2, 10000),
        (23, 2, 'Air', 'All I Need', 3, 10000), (31, 3, 'Air', 'Sexy Boy', 1, 10000),
        (41, 4, 'Air', 'One', 1, 10000), (42, 4, 'Air', 'Two', 2, 10000);";

struct World {
    root: tempfile::TempDir,
    db: Db,
    folders: Folders,
}

impl World {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        for folder in ["music", "downloads"] {
            fs::create_dir(root.path().join(folder)).unwrap();
        }
        noise(root.path(), "ten.flac", &[]);
        noise(root.path(), "ten.mp3", &["-b:a", "128k"]);
        noise(root.path(), "four.mp3", &["-t", "4"]);
        let db = Db::open(&root.path().join("test.db")).unwrap();
        db.write(|tx| {
            tx.execute_batch(LIBRARY)?;
            catalogue::choose_targets(tx, 1)?;
            catalogue::link_songs(tx, 1)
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

    fn music(&self, path: &str) -> std::path::PathBuf {
        self.folders.music.join(path)
    }

    /// Puts a file into the library, with the tags of the track.
    async fn file(&self, sound: &str, path: &str, track: i64) {
        let full = self.music(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::copy(self.root.path().join(sound), &full).unwrap();
        let sheet = self.db.read(move |c| Sheet::of_track(c, track)).await;
        write_tags(&full, &sheet.unwrap().unwrap(), None).unwrap();
        self.index(path, track).await;
    }

    async fn index(&self, path: &str, track: i64) {
        let read = look_at(&self.folders.music, LibraryPath::new(path).unwrap()).unwrap();
        self.db
            .write(move |tx| index::store_file_as(tx, &read, Some(track), 1))
            .await
            .unwrap();
    }

    async fn blocking<T: Send + 'static>(
        &self,
        task: impl FnOnce(&Db, &Folders) -> T + Send + 'static,
    ) -> T {
        let (db, folders) = (self.db.clone(), self.folders.clone());
        tokio::task::spawn_blocking(move || task(&db, &folders))
            .await
            .unwrap()
    }

    async fn plan(&self, task: Task) -> i64 {
        let plan = self.db.write(move |tx| tidy::begin(tx, task)).await;
        let plan = plan.unwrap();
        self.blocking(move |db, folders| tidy::make(db, folders, plan, task))
            .await
            .unwrap();
        plan
    }

    async fn apply(&self, plan: i64) {
        let is_ready = self.db.write(move |tx| tidy::start_applying(tx, plan));
        assert!(is_ready.await.unwrap());
        self.blocking(move |db, folders| tidy::apply(db, folders, plan))
            .await
            .unwrap();
    }

    async fn undo(&self, plan: i64) -> usize {
        self.blocking(move |db, folders| tidy::undo(db, folders, plan))
            .await
            .unwrap()
    }

    /// The listed changes: from, to or what stays, whether they are chosen,
    /// and their state.
    async fn changes(&self, plan: i64) -> Vec<(String, String, bool, String)> {
        self.db
            .read(move |c| {
                c.prepare(
                    "SELECT path, coalesce(to_path, keeps, tags), is_chosen, state
                     FROM plan_change WHERE plan_id = ?1 ORDER BY path",
                )?
                .query_map([plan], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect()
            })
            .await
            .unwrap()
    }

    /// Every file on the disk with its track in the database.
    async fn files(&self) -> BTreeMap<String, i64> {
        let known: BTreeMap<String, i64> = self
            .db
            .read(|c| {
                c.prepare("SELECT path, track_id FROM file")?
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect()
            })
            .await
            .unwrap();
        let mut found = Vec::new();
        walk(&self.folders.music, &self.folders.music, &mut found);
        found.sort();
        assert_eq!(found, known.keys().cloned().collect::<Vec<_>>());
        known
    }

    async fn scan_finds_nothing_new(&self) {
        let report = self
            .blocking(|db, folders| scan(db, &folders.music, false, &Progress::default()).unwrap());
        let report = report.await;
        assert_eq!((report.added, report.changed, report.moved), (0, 0, 0));
    }
}

fn walk(root: &Path, folder: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            walk(root, &path, found);
        } else {
            let path = path.strip_prefix(root).unwrap();
            found.push(path.to_str().unwrap().to_owned());
        }
    }
}

#[tokio::test]
async fn renaming_does_what_the_preview_says_and_can_be_undone() {
    let world = World::new().await;
    // Two files with each other's names, a second copy, one that is right,
    // and two that change before the plan is applied or are left out.
    world
        .file("ten.mp3", "Air/1990 - Demos/1-02 Two.mp3", 41)
        .await;
    world
        .file("ten.mp3", "Air/1990 - Demos/1-01 One.mp3", 42)
        .await;
    world.file("ten.mp3", "x/copy.mp3", 41).await;
    world
        .file("ten.flac", "Air/1998 - Sexy Boy/1-01 Sexy Boy.flac", 31)
        .await;
    world.file("ten.mp3", "x/changes.mp3", 11).await;
    world.file("ten.mp3", "x/stays.mp3", 12).await;
    let before = world.files().await;

    let plan = world.plan(Task::Rename).await;
    let listed = world.changes(plan).await;
    let listed: Vec<_> = listed.iter().map(|(a, b, ..)| (&a[..], &b[..])).collect();
    assert_eq!(
        listed,
        [
            (
                "Air/1990 - Demos/1-01 One.mp3",
                "Air/1990 - Demos/1-02 Two.mp3"
            ),
            (
                "Air/1990 - Demos/1-02 Two.mp3",
                "Air/1990 - Demos/1-01 One.mp3"
            ),
            (
                "x/changes.mp3",
                "Air/1998 - Moon Safari/1-01 La femme d'argent.mp3"
            ),
            // A second copy gets no number. It is left unticked.
            ("x/copy.mp3", "Air/1990 - Demos/1-01 One.mp3"),
            ("x/stays.mp3", "Air/1998 - Moon Safari/1-02 Sexy Boy.mp3"),
        ]
    );
    // Nothing happened yet.
    assert_eq!(world.files().await, before);
    fs::write(world.music("x/changes.mp3"), "something else").unwrap();
    world
        .db
        .write(|tx| {
            let sql = "UPDATE plan_change SET is_chosen = 0 WHERE path = 'x/stays.mp3'";
            tx.execute(sql, [])
        })
        .await
        .unwrap();
    world.apply(plan).await;

    let states: Vec<String> = { world.changes(plan).await.into_iter() }
        .map(|(.., state)| state)
        .collect();
    // Two files that want each other's names cannot both go first.
    assert_eq!(
        states,
        ["skipped", "skipped", "skipped", "planned", "planned"]
    );
    let after = world.files().await;
    assert_eq!(after["x/copy.mp3"], 41);
    assert_eq!(after["x/stays.mp3"], 12);
    assert_eq!(after["x/changes.mp3"], 11);
    assert_eq!(world.undo(plan).await, 0);
    assert_eq!(world.files().await, before);
}

#[tokio::test]
async fn names_can_move_along_a_row() {
    let world = World::new().await;
    world
        .file("ten.mp3", "Air/1990 - Demos/1-02 Two.mp3", 41)
        .await;
    world.file("ten.mp3", "a.mp3", 42).await;
    let before = world.files().await;
    let plan = world.plan(Task::Rename).await;
    world.apply(plan).await;
    let after = world.files().await;
    assert_eq!(after["Air/1990 - Demos/1-01 One.mp3"], 41);
    assert_eq!(after["Air/1990 - Demos/1-02 Two.mp3"], 42);
    assert!(
        world
            .changes(world.plan(Task::Rename).await)
            .await
            .is_empty()
    );
    assert_eq!(world.undo(plan).await, 0);
    assert_eq!(world.files().await, before);
    world.scan_finds_nothing_new().await;
}

#[tokio::test]
async fn only_surplus_copies_of_the_same_length_are_recycled() {
    let world = World::new().await;
    world.file("ten.mp3", "a/poor.mp3", 41).await;
    world.file("ten.flac", "a/good.flac", 41).await;
    world.file("four.mp3", "a/short.mp3", 41).await;
    world.file("ten.flac", "b/album.flac", 22).await;
    world.file("ten.mp3", "b/single.mp3", 31).await;
    let before = world.files().await;
    let plan = world.plan(Task::Duplicates).await;
    let line = |path: &str, keeps: &str, chosen, state: &str| {
        (path.to_owned(), keeps.to_owned(), chosen, state.to_owned())
    };
    assert_eq!(
        world.changes(plan).await,
        [
            line("a/poor.mp3", "a/good.flac", true, "planned"),
            // On another release, so the user has to decide.
            line("b/single.mp3", "b/album.flac", false, "planned"),
        ]
    );
    world.apply(plan).await;
    let after = world.files().await;
    assert!(!after.contains_key("a/poor.mp3") && after.contains_key("b/single.mp3"));
    assert_eq!(world.undo(plan).await, 0);
    assert_eq!(world.files().await, before);

    // Without the good copy, the poor one stays.
    let plan = world.plan(Task::Duplicates).await;
    fs::remove_file(world.music("a/good.flac")).unwrap();
    world.apply(plan).await;
    assert_eq!(world.changes(plan).await[0].3, "skipped");
    assert!(world.music("a/poor.mp3").is_file());
}

#[tokio::test]
async fn editions_are_merged_into_the_one_being_completed() {
    let world = World::new().await;
    world.file("ten.mp3", "old/1.mp3", 11).await;
    world.file("ten.mp3", "old/2.mp3", 12).await;
    world.file("ten.flac", "single/1.flac", 31).await;
    world.file("ten.mp3", "Demos/1.mp3", 41).await;
    let before = world.files().await;
    let plan = world.plan(Task::Merge).await;
    let deluxe = "Air/2008 - Moon Safari (Deluxe Edition)";
    let (first, second) = (
        format!("{deluxe}/1-01 La femme d'argent.mp3"),
        format!("{deluxe}/1-02 Sexy Boy.flac"),
    );
    let listed = world.changes(plan).await;
    let listed: Vec<_> = { listed.into_iter() }.map(|(a, b, ..)| (a, b)).collect();
    // Of two files for one song, the better one.
    assert_eq!(
        listed,
        [
            ("old/1.mp3".to_owned(), first.clone()),
            ("single/1.flac".to_owned(), second.clone()),
        ]
    );
    world.apply(plan).await;
    let after = world.files().await;
    assert_eq!((after[&first], after[&second]), (21, 22));
    let path = LibraryPath::new(&second).unwrap();
    let (_, tags) = look_at(&world.folders.music, path)
        .unwrap()
        .content
        .unwrap();
    assert_eq!(tags.album.unwrap(), "Moon Safari (Deluxe Edition)");
    assert_eq!(tags.number, Some(2));
    world.scan_finds_nothing_new().await;

    assert_eq!(world.undo(plan).await, 0);
    assert_eq!(world.files().await, before);
    let path = LibraryPath::new("single/1.flac").unwrap();
    let (_, tags) = look_at(&world.folders.music, path)
        .unwrap()
        .content
        .unwrap();
    assert_eq!(tags.album.unwrap(), "Sexy Boy");
}

#[tokio::test]
async fn only_the_listed_tags_are_corrected() {
    let world = World::new().await;
    for (sound, path, track) in [
        ("ten.mp3", "a.mp3", 23),
        ("ten.flac", "b.flac", 22),
        // No provider lists this album, so its tags are all that is known.
        ("ten.mp3", "c.mp3", 41),
    ] {
        world.file(sound, path, track).await;
        let sheet = Sheet {
            title: "Track 7".into(),
            artist: "Air".into(),
            album: "Moon Safari (Deluxe Edition)".into(),
            album_artist: "Air".into(),
            disc: 1,
            number: Some(7),
            isrc: Some("MINE".into()),
            ..Sheet::default()
        };
        write_tags(&world.music(path), &sheet, None).unwrap();
        world.index(path, track).await;
    }
    world
        .db
        .write(|tx| tx.execute("UPDATE file SET verify_state = 'verified'", []))
        .await
        .unwrap();
    let plan = world.plan(Task::Retag).await;
    let listed = world.changes(plan).await;
    assert_eq!(listed.len(), 2);
    assert_eq!(
        listed[0].1,
        r#"[["Title","Track 7","All I Need"],["Song number","7","3"]]"#
    );
    world.apply(plan).await;
    let path = LibraryPath::new("a.mp3").unwrap();
    let (_, tags) = look_at(&world.folders.music, path)
        .unwrap()
        .content
        .unwrap();
    assert_eq!(tags.title.unwrap(), "All I Need");
    assert_eq!(tags.isrc.unwrap(), "MINE");
    assert!(
        world
            .changes(world.plan(Task::Retag).await)
            .await
            .is_empty()
    );
    world.scan_finds_nothing_new().await;
    let verified = world.db.read(|c| {
        let sql = "SELECT count(*) FROM file WHERE verify_state = 'verified'";
        c.query_row(sql, [], |row| row.get::<_, i64>(0))
    });
    assert_eq!(verified.await.unwrap(), 3);
}

#[tokio::test]
async fn tasks_run_on_their_own_only_when_they_are_switched_on() {
    let world = World::new().await;
    world.file("ten.mp3", "a.mp3", 41).await;
    let app = app(&world.db, world.root.path(), no_providers());
    app.tidy.run_automatic().await.unwrap();
    assert!(world.files().await.contains_key("a.mp3"));
    world
        .db
        .write(|tx| {
            let mut preferences = vibedigger::preferences::Preferences::load(tx)?;
            preferences.automatic.rename = true;
            preferences.save(tx)
        })
        .await
        .unwrap();
    app.tidy.run_automatic().await.unwrap();
    let files = world.files().await;
    assert!(files.contains_key("Air/1990 - Demos/1-01 One.mp3"));
}

#[tokio::test]
async fn lyrics_go_where_their_song_goes() {
    let world = World::new().await;
    world.file("ten.mp3", "x/one.mp3", 41).await;
    fs::write(world.music("x/one.lrc"), "[00:01.00] one").unwrap();
    fs::write(world.music("x/one.pdf"), "a booklet").unwrap();
    let plan = world.plan(Task::Rename).await;
    world.apply(plan).await;
    let lyrics = world.music("Air/1990 - Demos/1-01 One.lrc");
    assert_eq!(fs::read_to_string(&lyrics).unwrap(), "[00:01.00] one");
    assert!(!world.music("x/one.lrc").exists() && world.music("x/one.pdf").is_file());
    assert_eq!(world.undo(plan).await, 0);
    assert!(!lyrics.exists() && world.music("x/one.lrc").is_file());
}

#[tokio::test]
async fn a_surplus_copy_leaves_its_lyrics_to_the_one_that_stays() {
    let world = World::new().await;
    world.file("ten.mp3", "a/poor.mp3", 41).await;
    world.file("ten.flac", "a/good.flac", 41).await;
    fs::write(world.music("a/poor.lrc"), "[00:01.00] one").unwrap();
    let plan = world.plan(Task::Duplicates).await;
    world.apply(plan).await;
    assert!(!world.music("a/poor.lrc").exists());
    let kept = fs::read_to_string(world.music("a/good.lrc")).unwrap();
    assert_eq!(kept, "[00:01.00] one");
    assert_eq!(world.undo(plan).await, 0);
    assert!(world.music("a/poor.lrc").is_file() && world.music("a/good.lrc").is_file());

    // The recycle bin forgets the lyrics with the file.
    let plan = world.plan(Task::Duplicates).await;
    world.apply(plan).await;
    let work = world.folders.work();
    let mut found = Vec::new();
    walk(&work, &work, &mut found);
    assert_eq!(found.len(), 2, "{found:?}");
    let emptied = world.blocking(|db, folders| moves::delete_older(db, folders, -10));
    emptied.await.unwrap();
    found.clear();
    walk(&work, &work, &mut found);
    assert!(found.is_empty(), "{found:?}");
}

/// One album listed twice by a provider: the files stay where they are.
#[tokio::test]
async fn files_do_not_move_between_two_equal_editions() {
    let world = World::new().await;
    world
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO artist (id, name, name_key) VALUES (2, 'Lân', 'lân');
                 INSERT INTO album (id, artist_id, title, title_key, kind, release_date,
                                    track_count, source, source_id, songs_checked_at)
                 VALUES (5, 2, 'Đôi Bờ', 'đôi bờ', 'ep', '2020-01-01', 1, 'x', '5', 1),
                        (6, 2, 'Đôi Bờ', 'đôi bờ', 'ep', '2019-07-25', 1, 'x', '6', 1);
                 INSERT INTO track (id, album_id, artist_credit, title, number, duration_ms)
                 VALUES (51, 5, 'Lân', 'Đôi Bờ', 1, 10000),
                        (61, 6, 'Lân', 'Đôi Bờ', 1, 10000);",
            )?;
            catalogue::link_songs(tx, 2)?;
            catalogue::choose_targets(tx, 2)
        })
        .await
        .unwrap();
    // On the edition that is listed second.
    world.file("ten.mp3", "Lân/a.mp3", 61).await;
    world
        .db
        .write(|tx| catalogue::choose_targets(tx, 2))
        .await
        .unwrap();
    let plan = world.plan(Task::Merge).await;
    assert!(world.changes(plan).await.is_empty());
}

/// Both editions name the file alike, so it changes edition and not its place.
#[tokio::test]
async fn a_merge_holds_when_the_file_keeps_its_name() {
    let world = World::new().await;
    world
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO artist (id, name, name_key) VALUES (2, 'Adele', 'adele');
                 INSERT INTO album (id, artist_id, title, title_key, kind, release_date,
                                    track_count, source, source_id, songs_checked_at)
                 VALUES (5, 2, '19', '19', 'album', '2008-06-16', 1, 'x', '5', 1),
                        (6, 2, '19', '19', 'album', '2008-11-17', 2, 'x', '6', 1);
                 INSERT INTO track (id, album_id, artist_credit, title, number, duration_ms)
                 VALUES (51, 5, 'Adele', 'Daydreamer', 1, 10000),
                        (61, 6, 'Adele', 'Daydreamer', 1, 10000),
                        (62, 6, 'Adele', 'Hiding My Heart', 2, 10000);",
            )?;
            catalogue::link_songs(tx, 2)?;
            catalogue::choose_targets(tx, 2)
        })
        .await
        .unwrap();
    world.file("ten.mp3", "a.mp3", 51).await;
    let first = world.plan(Task::Merge).await;
    world.apply(first).await;
    let path = world.files().await.into_keys().next().unwrap();
    // The same name, but on the smaller edition.
    world.index(&path, 51).await;

    let plan = world.plan(Task::Merge).await;
    world.apply(plan).await;
    assert_eq!(world.files().await[&path], 61);
    let again = world.plan(Task::Merge).await;
    assert!(world.changes(again).await.is_empty());

    assert_eq!(world.undo(plan).await, 0);
    assert_eq!(world.files().await[&path], 51);
    assert!(world.music(&path).is_file());
}

#[tokio::test]
async fn only_the_newest_run_can_be_undone() {
    let world = World::new().await;
    world.file("ten.mp3", "a/poor.mp3", 41).await;
    world.file("ten.flac", "a/good.flac", 41).await;
    let before = world.files().await;
    let app = app(&world.db, world.root.path(), no_providers());
    let rename = world.plan(Task::Rename).await;
    world.apply(rename).await;
    let surplus = world.plan(Task::Duplicates).await;
    world.apply(surplus).await;
    let runs = world.db.read(tidy::runs).await.unwrap();
    let ids: Vec<i64> = runs.iter().map(|run| run.id).collect();
    assert_eq!(ids, [surplus, rename]);
    assert_eq!((runs[1].files, runs[1].album.as_str()), (2, "1990 - Demos"));

    assert_eq!(app.tidy.undo(rename).await.unwrap(), None);
    assert_eq!(app.tidy.undo(surplus).await.unwrap(), Some(0));
    // The recycled file gets a new number, and the rename still finds it.
    assert_eq!(app.tidy.undo(rename).await.unwrap(), Some(0));
    assert_eq!(world.files().await, before);
    assert!(world.db.read(tidy::runs).await.unwrap().is_empty());
    assert_eq!(app.tidy.undo(rename).await.unwrap(), None);
}

#[tokio::test]
async fn a_file_that_cannot_go_back_can_be_tried_again() {
    let world = World::new().await;
    world.file("ten.mp3", "x/one.mp3", 41).await;
    let plan = world.plan(Task::Rename).await;
    world.apply(plan).await;
    // Something else took its old name.
    fs::create_dir_all(world.music("x")).unwrap();
    fs::write(world.music("x/one.mp3"), "in the way").unwrap();
    assert_eq!(world.undo(plan).await, 1);
    let runs = world.db.read(tidy::runs).await.unwrap();
    assert_eq!((runs[0].id, runs[0].files), (plan, 1));

    fs::remove_file(world.music("x/one.mp3")).unwrap();
    assert_eq!(world.undo(plan).await, 0);
    assert!(world.music("x/one.mp3").is_file());
    assert!(world.db.read(tidy::runs).await.unwrap().is_empty());
}

#[tokio::test]
async fn history_returns_the_newest_ten_runs_without_removing_older_records() {
    let world = World::new().await;
    world
        .db
        .write(|tx| {
            tx.execute_batch(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<12)
         INSERT INTO plan(id, task, state, created_at) SELECT i,'rename','done',i FROM n;
         INSERT INTO file_op(id,batch,kind,from_path,to_path,state,created_at)
         SELECT id,id,'rename','music/old','music/new','done',id FROM plan;",
            )
        })
        .await
        .unwrap();
    let runs = world.db.read(tidy::runs).await.unwrap();
    assert_eq!(runs.len(), 10);
    assert_eq!((runs[0].id, runs[9].id), (12, 3));
    assert_eq!(
        world
            .db
            .read(
                |c| c.query_row("SELECT count(*) FROM file_op", [], |row| row
                    .get::<_, i64>(0))
            )
            .await
            .unwrap(),
        12
    );
}
