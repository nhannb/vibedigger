//! Files from the import folder, up to their place in the library.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use common::{Ears, Shelf, fake_flac, no_providers, noise};
use rusqlite::types::FromSql;
use serde_json::{Value, json};
use tower::ServiceExt;
use vibedigger::contracts::Discography;
use vibedigger::db::Db;
use vibedigger::library::tags;
use vibedigger::web::router;

const PLACE: &str = "Air/1998 - Moon Safari/1-02 Sexy Boy.flac";

struct World {
    root: tempfile::TempDir,
    db: Db,
    shelf: Arc<Shelf>,
    ears: Arc<Ears>,
    router: Router,
}

impl World {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        for folder in ["music", "downloads", "import", "made"] {
            fs::create_dir(root.path().join(folder)).unwrap();
        }
        let shelf = Shelf::new("one").artist(
            "air",
            "Air",
            &[
                ("Moon Safari", "1998", 4),
                ("Moon Safari Remixes", "1999", 4),
            ],
        );
        let shelf = shelf
            .songs(
                "air/Moon Safari/4",
                &[
                    ("La femme d'argent", 10),
                    ("Sexy Boy", 10),
                    ("All I Need", 10),
                    ("Talisman", 10),
                ],
            )
            .songs(
                "air/Moon Safari Remixes/4",
                &[("Sexy Boy (Remix)", 10), ("Kelly", 200)],
            );
        let shelf = Arc::new(shelf);
        let ears = Arc::new(Ears::default());
        ears.hear("Air", "Sexy Boy");
        let db = Db::open(&root.path().join("test.db")).unwrap();
        let mut providers = no_providers();
        providers.discographies = vec![Arc::clone(&shelf) as Arc<dyn Discography>];
        providers.sounds = Some(ears.clone());
        let app = common::app(&db, root.path(), providers);
        tokio::spawn(Arc::clone(&app.downloads).run());
        Self {
            router: router(app),
            root,
            db,
            shelf,
            ears,
        }
    }

    /// Puts a file that was made into the import folder.
    fn put(&self, file: &Path, path: &str) -> PathBuf {
        let to = self.root.path().join("import").join(path);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(file, &to).unwrap();
        to
    }

    fn good(&self) -> PathBuf {
        noise(&self.root.path().join("made"), "good.flac", &[])
    }

    async fn call(&self, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/{path}"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let answer = self.router.clone().oneshot(request).await.unwrap();
        let status = answer.status();
        let body = to_bytes(answer.into_body(), 1_000_000).await.unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        (
            status,
            serde_json::from_str(&text).unwrap_or(Value::String(text)),
        )
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call("GET", path, Value::Null).await;
        assert!(status.is_success(), "{path}: {status} {body}");
        body
    }

    async fn change(&self, method: &str, path: &str, body: Value) {
        let (status, body) = self.call(method, path, body).await;
        assert!(status.is_success(), "{path}: {status} {body}");
    }

    /// Looks through the folder, and answers the albums in it.
    async fn look(&self) -> Vec<Value> {
        self.change("POST", "imports/look", Value::Null).await;
        for _ in 0..500 {
            let list = self.get("imports").await;
            if list["looking"] == false {
                assert_eq!(list["problem"], Value::Null);
                return list["items"].as_array().unwrap().clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("it never stopped looking");
    }

    /// The only album in the folder, with what an import would do.
    async fn album(&self) -> Value {
        let list = self.look().await;
        assert_eq!(list.len(), 1, "{list:?}");
        self.get(&format!("imports/{}", list[0]["id"])).await
    }

    /// Starts the import of everything in the plan.
    async fn start(&self, album: &Value, replaces: Value) -> (StatusCode, Value) {
        let files = album["plan"]["files"].as_array().unwrap().iter();
        let ticks = files
            .map(|step| json!({"file": step["file"], "song": step["song"], "replaces": replaces}));
        let release = &album["release"]["release"];
        let body = json!({"source": release["source"], "id": release["id"],
                          "files": ticks.collect::<Vec<_>>()});
        self.call("POST", &format!("imports/{}/start", album["id"]), body)
            .await
    }

    async fn ask<T: FromSql + Send + 'static>(&self, sql: &'static str) -> T {
        let answer = self
            .db
            .read(move |c| c.query_row(sql, [], |row| row.get(0)));
        answer.await.unwrap()
    }

    async fn until_over(&self) -> String {
        for _ in 0..1000 {
            let sql = "SELECT count(*) = 0 FROM download
                       WHERE state NOT IN ('done', 'quarantined', 'failed', 'cancelled')";
            if self.ask::<bool>(sql).await {
                let sql = "SELECT state || ': ' || coalesce(error, '') FROM download
                           ORDER BY id DESC LIMIT 1";
                return self.ask(sql).await;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the import never ended");
    }

    fn files(&self, folder: &str) -> BTreeSet<String> {
        let root = self.root.path().join(folder);
        let mut found = BTreeSet::new();
        let mut open = vec![root.clone()];
        while let Some(next) = open.pop() {
            for entry in fs::read_dir(next).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    open.push(path);
                } else {
                    found.insert(path.strip_prefix(&root).unwrap().display().to_string());
                }
            }
        }
        found
    }
}

fn set(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|&path| path.to_owned()).collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_album_is_proposed_previewed_and_imported() {
    let world = World::new().await;
    let good = world.good();
    // The file has no tags, so its name and folder say what it is.
    world.put(&good, "Air - Moon Safari (1998) [FLAC]/02 - Sexy Boy.flac");
    world.put(&good, "Air - Moon Safari (1998) [FLAC]/cover notes.txt");
    let album = world.album().await;
    assert_eq!(album["matched_title"], "Moon Safari");
    assert!(album["score"].as_i64().unwrap() >= 75, "{}", album["score"]);
    assert_eq!((&album["files_in_folder"].as_array().unwrap().len()), &1);
    let step = &album["plan"]["files"][0];
    assert_eq!(
        (&step["path"], &step["song"], &step["existing"]),
        (&json!(PLACE), &json!(1), &Value::Null)
    );
    // The preview leaves nothing behind.
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM artist").await, 0);
    assert!(world.files("music").is_empty());

    let (status, started) = world.start(&album, Value::Null).await;
    assert_eq!((status, &started["files"]), (StatusCode::OK, &json!(1)));
    assert_eq!(world.until_over().await, "done: ");
    assert_eq!(world.files("music"), set(&[PLACE]));
    let row: String = world
        .ask("SELECT title || ' ' || verify_state FROM file JOIN track ON track.id = track_id")
        .await;
    assert_eq!(row, "Sexy Boy verified");
    let (_, tags) = tags::read(&world.root.path().join("music").join(PLACE)).unwrap();
    assert_eq!(tags.album.as_deref(), Some("Moon Safari"));
    // The original is gone, and what is no music stays.
    assert_eq!(
        world.files("import"),
        set(&["Air - Moon Safari (1998) [FLAC]/cover notes.txt"])
    );
    assert!(world.files("downloads").is_empty());
    assert!(world.look().await.is_empty());
    // The rest of the album can be fetched now.
    let missing = "SELECT count(*) FROM track WHERE NOT EXISTS
                       (SELECT 1 FROM file WHERE track_id = track.id)";
    assert_eq!(world.ask::<i64>(missing).await, 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_fails_its_check_goes_to_quarantine_and_the_original_stays() {
    let world = World::new().await;
    let path = "Air/Moon Safari/02 Sexy Boy.flac";
    let original = world.put(&fake_flac(&world.root.path().join("made")), path);
    let before = fs::read(&original).unwrap();
    let album = world.album().await;
    world.start(&album, Value::Null).await;
    let ended = world.until_over().await;
    assert!(
        ended.starts_with("quarantined: ") && ended.contains("lossy"),
        "{ended}"
    );
    assert!(world.files("music").is_empty());
    assert_eq!(fs::read(&original).unwrap(), before);
    let source: String = world.ask("SELECT source FROM quarantine").await;
    assert_eq!(source, format!("Import folder: {path}"));
    let album = world.album().await;
    assert_eq!(album["files_in_folder"][0]["state"], "quarantined");

    // On the user's word it goes in, and only then the original goes.
    let (status, _) = world.call("POST", "quarantine/1/import", Value::Null).await;
    assert!(status.is_success());
    assert_eq!(world.until_over().await, "done: ");
    assert_eq!(world.files("music"), set(&[PLACE]));
    assert!(world.files("import").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_song_and_a_damaged_file_are_put_aside() {
    let world = World::new().await;
    world.ears.hear("Metallica", "One");
    let good = world.good();
    let original = world.put(&good, "Air/Moon Safari/02 Sexy Boy.flac");
    let album = world.album().await;
    world.start(&album, Value::Null).await;
    let ended = world.until_over().await;
    assert!(ended.starts_with("quarantined: Another"), "{ended}");
    fs::remove_file(original).unwrap();

    let whole = fs::read(good).unwrap();
    let cut = world.root.path().join("made/cut.flac");
    fs::write(&cut, &whole[..whole.len() / 2]).unwrap();
    world.put(&cut, "Air/Moon Safari/03 All I Need.flac");
    let album = world.album().await;
    world.start(&album, Value::Null).await;
    let ended = world.until_over().await;
    assert!(ended.starts_with("quarantined: "), "{ended}");
    assert!(world.files("music").is_empty());
    assert_eq!(world.files("import").len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_library_file_is_only_replaced_when_the_user_says_so() {
    let world = World::new().await;
    let good = world.good();
    let path = "Air/Moon Safari/02 Sexy Boy.flac";
    world.put(&good, path);
    let album = world.album().await;
    world.start(&album, Value::Null).await;
    world.until_over().await;
    let library = world.root.path().join("music").join(PLACE);
    let first = fs::read(&library).unwrap();

    // The same song once more, with another sound.
    let other = noise(
        &world.root.path().join("made"),
        "other.flac",
        &["-af", "volume=0.5"],
    );
    let original = world.put(&other, path);
    let album = world.album().await;
    let step = &album["plan"]["files"][0];
    assert_eq!(
        (&step["existing"]["path"], &step["path"]),
        (&json!(PLACE), &json!(PLACE))
    );
    let (status, why) = world.start(&album, Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(why, format!("The library has {PLACE} already"));
    assert_eq!(fs::read(&library).unwrap(), first);
    assert!(original.is_file());

    let (status, _) = world.start(&album, step["existing"]["id"].clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(world.until_over().await, "done: ");
    assert_ne!(fs::read(&library).unwrap(), first);
    assert_eq!(world.files("music"), set(&[PLACE]));
    // The old one can be put back.
    let reason: String = world.ask("SELECT reason FROM recycled").await;
    assert_eq!(reason, "Replaced by a file from the import folder");
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM file").await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_file_with_that_name_is_left_alone() {
    let world = World::new().await;
    let stranger = world.root.path().join("music").join(PLACE);
    fs::create_dir_all(stranger.parent().unwrap()).unwrap();
    fs::write(&stranger, "not indexed").unwrap();
    world.put(&world.good(), "Air/Moon Safari/02 Sexy Boy.flac");
    let album = world.album().await;
    let free = PLACE.replace(".flac", " (2).flac");
    assert_eq!(album["plan"]["files"][0]["path"], free);
    world.start(&album, Value::Null).await;
    assert_eq!(world.until_over().await, "done: ");
    assert_eq!(world.files("music"), set(&[PLACE, &free]));
    assert_eq!(fs::read(&stranger).unwrap(), b"not indexed");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_arrives_meanwhile_is_not_replaced() {
    let world = World::new().await;
    world.put(&world.good(), "Air/Moon Safari/02 Sexy Boy.flac");
    let album = world.album().await;
    // It is in the library by the time that the check is over.
    world.start(&album, Value::Null).await;
    world
        .db
        .write(|tx| {
            tx.execute(
                "INSERT INTO file (track_id, path, size, mtime_ns, format, added_at)
                 SELECT track_id, 'x.flac', 1, 1, 'flac', 1 FROM download",
                [],
            )
        })
        .await
        .unwrap();
    let ended = world.until_over().await;
    assert!(ended.starts_with("failed: You have this song"), "{ended}");
    assert!(world.files("music").is_empty());
    assert_eq!(world.files("import").len(), 1);
    assert!(world.files("downloads").is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_corrects_the_match() {
    let world = World::new().await;
    // Nothing fits this.
    world.put(&world.good(), "Unknown/x1.flac");
    let album = world.album().await;
    assert_eq!(
        (&album["release"], &album["plan"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(album["others"].as_array().unwrap().len(), 2);
    let id = &album["id"];
    let choice = json!({"source": "one", "id": "air/Moon Safari/4"});
    let path = format!("imports/{id}/release");
    world.change("PUT", &path, choice).await;
    let file = &album["files_in_folder"][0]["id"];
    let path = format!("imports/{id}/files/{file}");
    world.change("PUT", &path, json!({"song": 1})).await;
    let (status, _) = world.call("PUT", &path, json!({"song": 9})).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Looking again does not undo it.
    let album = world.album().await;
    assert_eq!(album["plan"]["files"][0]["path"], PLACE);
    // A list that the page showed before another change is not carried out.
    world.change("PUT", &path, json!({"song": 2})).await;
    let (status, _) = world.start(&album, Value::Null).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM artist").await, 0);
    world.change("PUT", &path, json!({"song": null})).await;
    let album = world.album().await;
    assert_eq!(album["plan"]["files"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn it_asks_when_several_artists_have_the_name() {
    let world = World::new().await;
    world
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO artist (id, name, name_key, followed)
                 VALUES (1, 'Air', 'air', 1), (2, 'AIR', 'air', 1);",
            )
        })
        .await
        .unwrap();
    world.put(&world.good(), "Air/Moon Safari/02 Sexy Boy.flac");
    let album = world.album().await;
    assert_eq!(album["plan"]["is_undecided"], true);
    assert_eq!(album["plan"]["namesakes"].as_array().unwrap().len(), 2);
    let path = format!("imports/{}/artist", album["id"]);
    world.change("PUT", &path, json!({"id": 2})).await;
    let album = world.album().await;
    assert_eq!(album["plan"]["artist"]["id"], 2);
    world.change("PUT", &path, json!({"id": null})).await;
    let album = world.album().await;
    assert_eq!(album["plan"]["artist"], Value::Null);
    world.start(&album, Value::Null).await;
    assert_eq!(world.until_over().await, "done: ");
    let on: i64 = world
        .ask(
            "SELECT artist_id FROM file JOIN track ON track.id = track_id
              JOIN album ON album.id = album_id",
        )
        .await;
    assert!(on > 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outage_is_shown_and_tried_again() {
    let world = World::new().await;
    let good = world.good();
    world.put(&good, "Air/Moon Safari/CD1/02 Sexy Boy.flac");
    world.put(&good, "Air/Moon Safari/CD2/01 Bonus.flac");
    world.shelf.set_down(true);
    let list = world.look().await;
    // Two discs are one album.
    assert_eq!((list.len(), &list[0]["files"]), (1, &json!(2)));
    assert!(list[0]["error"].as_str().unwrap().starts_with("one: "));
    world.shelf.set_down(false);
    let album = world.album().await;
    assert_eq!(
        (&album["matched"], &album["error"]),
        (&json!(1), &Value::Null)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_import_folder_inside_the_library_is_refused() {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir_all(root.path().join("music/import")).unwrap();
    let mut folders = vibedigger::library::moves::Folders {
        music: root.path().join("music"),
        downloads: root.path().join("downloads"),
        import: root.path().join("music/import"),
    };
    assert!(folders.import_problem().unwrap().contains("music folder"));
    folders.import = root.path().join("nowhere");
    assert!(folders.import_problem().unwrap().contains("no folder"));
}

#[tokio::test(flavor = "multi_thread")]
async fn lyrics_come_along_and_outlive_a_replacement() {
    let world = World::new().await;
    let path = "Air/Moon Safari/02 Sexy Boy.flac";
    let theirs = world
        .root
        .path()
        .join("import/Air/Moon Safari/02 Sexy Boy.lrc");
    let ours = world
        .root
        .path()
        .join("music")
        .join(PLACE)
        .with_extension("lrc");
    world.put(&world.good(), path);
    fs::write(&theirs, "[00:01.00] first").unwrap();
    let album = world.album().await;
    world.start(&album, Value::Null).await;
    assert_eq!(world.until_over().await, "done: ");
    assert_eq!(fs::read_to_string(&ours).unwrap(), "[00:01.00] first");
    assert!(world.files("import").is_empty() && world.files("downloads").is_empty());
    let state: String = world.ask("SELECT state FROM lyrics").await;
    assert_eq!(state, "wanted");

    // The library's lyrics stay, and so do the others: nothing else has them.
    let other = noise(
        &world.root.path().join("made"),
        "other.flac",
        &["-af", "volume=0.5"],
    );
    world.put(&other, path);
    fs::write(&theirs, "[00:01.00] second").unwrap();
    let album = world.album().await;
    let existing = album["plan"]["files"][0]["existing"]["id"].clone();
    world.start(&album, existing).await;
    assert_eq!(world.until_over().await, "done: ");
    assert_eq!(world.files("music").len(), 2);
    assert_eq!(fs::read_to_string(&ours).unwrap(), "[00:01.00] first");
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "[00:01.00] second");
    assert_eq!(world.files("import").len(), 1);
}
