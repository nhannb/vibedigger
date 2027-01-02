//! The web API over a small library.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use axum::response::Response;
use futures_util::StreamExt;
use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::Tag;
use serde_json::{Value, json};
use tokio::task::JoinSet;
use tokio::time::{advance, pause, resume, timeout};
use tower::ServiceExt;
use vibedigger::contracts::{Answer, Outcome, Pictures, Provider, ProviderError};
use vibedigger::db::Db;
use vibedigger::jobs::ScanJob;
use vibedigger::web::router;

async fn app(sql: &'static str) -> (tempfile::TempDir, Db, Router) {
    let folder = tempfile::tempdir().unwrap();
    let db = Db::open(&folder.path().join("test.db")).unwrap();
    db.write(move |t| t.execute_batch(sql)).await.unwrap();
    let app = common::app(&db, folder.path(), common::no_providers());
    (folder, db, router(app))
}

async fn send(router: &Router, request: Request<Body>) -> (StatusCode, String) {
    let answer = router.clone().oneshot(request).await.unwrap();
    let status = answer.status();
    let body = to_bytes(answer.into_body(), 1_000_000).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

async fn get(router: &Router, path: &str) -> (StatusCode, String) {
    send(router, Request::get(path).body(Body::empty()).unwrap()).await
}

async fn json(router: &Router, path: &str) -> Value {
    let (status, body) = get(router, path).await;
    assert_eq!(status, StatusCode::OK, "{path}: {body}");
    serde_json::from_str(&body).unwrap()
}

const LIBRARY: &str = "
    INSERT INTO artist (id, name, name_key, followed) VALUES
        (1, 'AC/DC', 'ac dc', 1), (2, 'Air', 'air', 0);
    INSERT INTO album (id, artist_id, title, title_key, kind, release_date) VALUES
        (1, 1, 'Powerage', 'powerage', 'album', '1978'),
        (2, 2, 'Moon Safari', 'moon safari', 'album', '1998-01-16'),
        (3, 2, 'Talkie Walkie', 'talkie walkie', 'album', '2004');
    INSERT INTO track (id, album_id, artist_credit, title, number) VALUES
        (1, 2, 'Air', 'Sexy Boy', 2), (2, 2, 'Air', 'La femme d''argent', 1);
    INSERT INTO file (track_id, path, size, mtime_ns, format, bitrate, added_at, missing_since, read_error)
    VALUES (1, 'a.mp3', 1, 1, 'mp3', 320, 1, NULL, NULL), (1, 'a.flac', 1, 1, 'flac', 900, 1, 5, NULL),
        (NULL, 'bad.flac', 1, 1, NULL, NULL, 1, NULL, 'broken'), (NULL, 'x.mp3', 1, 1, 'mp3', 128, 1, NULL, NULL);";

#[tokio::test]
async fn tracks_include_album_art_when_available() {
    let (_folder, db, router) = app(LIBRARY).await;
    let hits = json(&router, "/api/tracks").await;
    assert_eq!(hits["items"][0].get("cover_url"), Some(&Value::Null));
    db.write(|t| t.execute_batch("UPDATE album SET cover_url = 'cover.jpg' WHERE id = 2"))
        .await
        .unwrap();
    let hits = json(&router, "/api/tracks").await;
    assert_eq!(hits["items"][0]["cover_url"], "cover.jpg");
}

#[tokio::test]
async fn tracks_filter_local_copies_by_title_artist_album_and_year() {
    let (_folder, _db, router) = app(LIBRARY).await;
    let hits = json(
        &router,
        "/api/tracks?search=boy&artist=AIR&album=saf&year=1998",
    )
    .await;
    assert_eq!(hits["total"], 1);
    assert_eq!(hits["items"][0]["album_id"], 2);
    for year in ["1998-1999", "%3E1997", "%3C1999"] {
        assert_eq!(
            json(&router, &format!("/api/tracks?year={year}")).await["total"],
            1
        );
    }
    for query in [
        "year=1999",
        "year=%3E1998",
        "year=1999-2001",
        "artist=other",
        "album=other",
        "search=_",
        "search=femme",
    ] {
        assert_eq!(
            json(&router, &format!("/api/tracks?{query}")).await["total"],
            0
        );
    }
}

#[tokio::test]
async fn unified_search_matches_artist_and_album_metadata() {
    let (_folder, _db, router) = app(LIBRARY).await;
    for (path, expected) in [
        ("albums?search=air", 0),
        ("albums?search=air&metadata=true", 1),
        ("tracks?search=air", 0),
        ("tracks?search=air&metadata=true", 1),
        ("tracks?search=safari&metadata=true", 1),
        ("tracks?search=air&metadata=true&year=1999", 0),
    ] {
        assert_eq!(
            json(&router, &format!("/api/{path}")).await["total"],
            expected,
            "{path}"
        );
    }
}

#[tokio::test]
async fn health_and_page_files() {
    let (_folder, db, router) = app("").await;
    assert_eq!(json(&router, "/api/health").await["database"], "ok");
    assert!(get(&router, "/").await.1.contains("<!doctype html>"));
    assert_eq!(get(&router, "/nothing").await.0, StatusCode::NOT_FOUND);
    db.write(|t| t.execute("DROP TABLE job_run", []))
        .await
        .unwrap();
    assert_eq!(
        get(&router, "/api/health").await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn lists_search_and_filter() {
    let (_folder, _db, router) = app(LIBRARY).await;
    let names = |page: &Value, key: &str| -> Vec<Value> {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item[key].clone())
            .collect()
    };
    let artists = json(&router, "/api/artists").await;
    // AC/DC has no files, but is followed. Air's second album has none.
    assert_eq!(
        (&artists["total"], names(&artists, "name")),
        (&json!(2), vec![json!("AC/DC"), json!("Air")])
    );
    assert_eq!(
        (
            &artists["items"][1]["albums"],
            &artists["items"][1]["tracks"]
        ),
        (&json!(1), &json!(1))
    );

    assert_eq!(
        names(&json(&router, "/api/artists?search=AC%2FDC").await, "id"),
        [json!(1)]
    );
    // A wildcard in a search is only a character.
    assert_eq!(json(&router, "/api/artists?search=_").await["total"], 0);
    let past_the_end = json(&router, "/api/artists?page=1").await;
    assert_eq!(
        (&past_the_end["total"], names(&past_the_end, "id").len()),
        (&json!(2), 0)
    );

    let albums = json(&router, "/api/albums").await;
    assert_eq!(names(&albums, "id"), [2]);
    assert_eq!(names(&albums, "cover_url"), [json!(null)]);
}

#[tokio::test]
async fn lists_carry_the_artwork_that_is_stored() {
    let (_folder, db, router) = app(LIBRARY).await;
    db.write(|t| {
        t.execute_batch(
            "UPDATE artist SET image_url = 'https://a.test/air.jpg' WHERE id = 2;
             UPDATE album SET family_id = 2 WHERE id IN (2, 3);
             UPDATE album SET cover_url = 'https://a.test/other.jpg' WHERE id = 3;",
        )
    })
    .await
    .unwrap();
    let artists = json(&router, "/api/artists?search=air").await;
    assert_eq!(artists["items"][0]["image_url"], "https://a.test/air.jpg");
    // The edition with files has no cover, so it borrows one of its family.
    let albums = json(&router, "/api/albums").await;
    assert_eq!(albums["items"][0]["cover_url"], "https://a.test/other.jpg");
}

#[tokio::test]
async fn suggestions_get_a_stored_picture_only_by_id() {
    let (_folder, db, router) = app(LIBRARY).await;
    db.write(|t| {
        t.execute_batch(
            r#"UPDATE artist SET mbid = 'abc', image_url = 'https://a.test/air.jpg' WHERE id = 2;
               INSERT INTO setting (key, value) VALUES ('discovery', '{"checked_at":1,
                   "history":"x","error":null,"shelves":[],"artists":[
                   {"name":"New","mbid":"abc","because":[]},
                   {"name":"Air","mbid":"other","because":[]}]}');"#,
        )
    })
    .await
    .unwrap();
    let found = json(&router, "/api/discovery").await;
    assert_eq!(found["portraits"], json!({"abc": "https://a.test/air.jpg"}));
}

#[tokio::test]
async fn an_album_shows_every_copy_of_a_song() {
    let (_folder, _db, router) = app(LIBRARY).await;
    let album = json(&router, "/api/albums/2").await;
    assert_eq!(
        (&album["title"], &album["artist"]),
        (&json!("Moon Safari"), &json!("Air"))
    );
    let songs = album["songs"].as_array().unwrap();
    let rows: Vec<_> = songs
        .iter()
        .map(|s| (s["title"].as_str(), s["format"].as_str(), &s["missing"]))
        .collect();
    assert_eq!(
        rows,
        [
            (Some("La femme d'argent"), None, &json!(false)),
            (Some("Sexy Boy"), Some("flac"), &json!(true)),
            (Some("Sexy Boy"), Some("mp3"), &json!(false)),
        ]
    );
    assert_eq!(
        get(&router, "/api/albums/99").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn files_that_need_attention_are_counted_and_listed() {
    let (_folder, _db, router) = app(LIBRARY).await;
    let library = json(&router, "/api/library").await;
    let counts = ["files", "missing", "unreadable", "untagged"].map(|key| library[key].clone());
    assert_eq!(counts, [3, 1, 1, 1]);
    for (problem, path) in [
        ("missing", "a.flac"),
        ("unreadable", "bad.flac"),
        ("untagged", "x.mp3"),
    ] {
        let page = json(&router, &format!("/api/files?problem={problem}")).await;
        assert_eq!(
            (&page["total"], &page["items"][0]["path"]),
            (&json!(1), &json!(path))
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_scan_that_cannot_run_says_why_and_other_sites_cannot_start_one() {
    let (_folder, _db, router) = app("").await;
    let post = |site: &str| {
        Request::post("/api/scan")
            .header("sec-fetch-site", site)
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(
        send(&router, post("cross-site")).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&router, post("same-origin")).await.0,
        StatusCode::ACCEPTED
    );
    for _ in 0..500 {
        let scan = json(&router, "/api/library").await["scan"].clone();
        // At first it has not even started.
        if scan["running"] == false && !scan["last"].is_null() {
            let error = scan["last"]["error"].as_str().unwrap();
            assert!(error.starts_with("cannot open the music folder"), "{error}");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("the scan never finished");
}

#[tokio::test]
async fn a_password_protects_library_data() {
    let folder = tempfile::tempdir().unwrap();
    let db = Db::open(&folder.path().join("test.db")).unwrap();
    let mut app = common::app(&db, folder.path(), common::no_providers());
    // "me:pass:word"
    let config: vibedigger::config::Config = toml::from_str("password = 'pass:word'").unwrap();
    assert_eq!(json(&router(app.clone()), "/api/session").await, "open");
    app.password = config.password;
    let router = router(app);
    let with = |login: &str| {
        let request = Request::get("/api/library").header("authorization", login);
        request.body(Body::empty()).unwrap()
    };
    assert_eq!(get(&router, "/api/health").await.0, StatusCode::OK);
    assert_eq!(
        get(&router, "/api/library").await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(json(&router, "/api/session").await, "locked");
    let login = |password: &str| {
        Request::post("/api/session")
            .header("content-type", "application/json")
            .body(Body::from(json!({"password":password}).to_string()))
            .unwrap()
    };
    assert_eq!(
        send(&router, login("wrong")).await.0,
        StatusCode::UNAUTHORIZED
    );
    let answer = router.clone().oneshot(login("pass:word")).await.unwrap();
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    let cookie = answer.headers()["set-cookie"].to_str().unwrap();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    let cookie = cookie.split(';').next().unwrap();
    let status = Request::get("/api/session")
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(status).await.unwrap();
    assert_eq!(
        to_bytes(response.into_body(), 100).await.unwrap(),
        r#""active""#
    );
    let library = || {
        Request::get("/api/library")
            .header("cookie", cookie)
            .body(Body::empty())
            .unwrap()
    };
    assert_eq!(send(&router, library()).await.0, StatusCode::OK);
    let logout = Request::delete("/api/session")
        .header("cookie", cookie)
        .body(Body::empty())
        .unwrap();
    assert_eq!(send(&router, logout).await.0, StatusCode::NO_CONTENT);
    assert_eq!(send(&router, library()).await.0, StatusCode::UNAUTHORIZED);
    let (status, _) = send(&router, with("Basic bWU6cGFzczp3b3Jk")).await;
    assert_eq!(status, StatusCode::OK);
    for wrong in ["Basic bWU6cGFzcw==", "Basic bWU6", "Bearer pass:word"] {
        let (status, _) = send(&router, with(wrong)).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{wrong}");
    }
}

#[tokio::test]
async fn a_clip_is_somewhere_else_and_not_kept() {
    let (_folder, db, router) = app(LIBRARY).await;
    let ask = |id: i64| {
        let request = Request::get(format!("/api/tracks/{id}/clip"));
        router.clone().oneshot(request.body(Body::empty()).unwrap())
    };
    let answer = ask(1).await.unwrap();
    assert_eq!(answer.status(), StatusCode::TEMPORARY_REDIRECT);
    assert_eq!(answer.headers()["location"], "https://clips.test/8.mp3");
    assert_eq!(answer.headers()["cache-control"], "no-store");
    assert_eq!(ask(99).await.unwrap().status(), StatusCode::NOT_FOUND);
    for (title, status) in [
        ("One", StatusCode::NOT_FOUND),
        ("Two", StatusCode::BAD_GATEWAY),
    ] {
        let sql = "UPDATE track SET title = ?1";
        db.write(move |tx| tx.execute(sql, [title])).await.unwrap();
        assert_eq!(ask(1).await.unwrap().status(), status);
    }
}

#[tokio::test]
async fn the_overview_has_wanted_songs_and_the_latest_albums() {
    let (_folder, db, router) = app(LIBRARY).await;
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO track (id, album_id, artist_credit, title) VALUES
                 (3, 1, 'AC/DC', 'Riff Raff'), (4, 3, 'Air', 'Run');
             INSERT INTO file (track_id, path, size, mtime_ns, format, added_at) VALUES
                 (3, 'c.mp3', 1, 1, 'mp3', 9), (2, 'b.mp3', 1, 1, 'mp3', 9);
             INSERT INTO wanted (track_id, added_at, next_try_at) VALUES (4, 1, 1);",
        )
    })
    .await
    .unwrap();
    let library = json(&router, "/api/library").await;
    assert_eq!(library["wanted"], 1);
    let latest = library["latest"].as_array().unwrap();
    // Each album once, and none without files.
    let ids: Vec<_> = latest.iter().map(|album| album["id"].clone()).collect();
    assert_eq!(ids, [2, 1]);
    let first = json!({"id": 2, "title": "Moon Safari", "artist": "Air", "cover_url": null,
                       "added_at": 9});
    assert_eq!(latest[0], first);
}

#[tokio::test]
async fn a_file_is_sent_whole_or_in_parts() {
    let (folder, _db, router) = app(LIBRARY).await;
    std::fs::create_dir(folder.path().join("music")).unwrap();
    std::fs::write(folder.path().join("music/a.mp3"), "0123456789").unwrap();
    std::fs::write(folder.path().join("music/a.flac"), "is marked as missing").unwrap();
    let ask = |id: i64, range: Option<&str>| {
        let mut request = Request::get(format!("/api/files/{id}/audio"));
        if let Some(range) = range {
            request = request.header("range", range);
        }
        router.clone().oneshot(request.body(Body::empty()).unwrap())
    };
    let answer = ask(1, None).await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()["content-type"], "audio/mpeg");
    assert_eq!(answer.headers()["accept-ranges"], "bytes");
    let part = ask(1, Some("bytes=3-5")).await.unwrap();
    assert_eq!(part.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(part.headers()["content-range"], "bytes 3-5/10");
    assert_eq!(to_bytes(part.into_body(), 100).await.unwrap(), "345");
    // Missing, gone without a scan, and never there.
    for id in [2, 4, 99] {
        let answer = ask(id, None).await.unwrap();
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{id}");
    }
    let album = json(&router, "/api/albums/2").await;
    let song = &album["songs"][1];
    assert_eq!(
        (&song["path"], &song["file_id"]),
        (&json!("a.flac"), &json!(2))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_check_lists_the_damaged_files() {
    let folder = tempfile::tempdir().unwrap();
    let db = Db::open(&folder.path().join("test.db")).unwrap();
    let music = folder.path().join("music");
    fs::create_dir(&music).unwrap();
    let good = common::noise(folder.path(), "good.flac", &[]);
    fs::copy(&good, music.join("good.flac")).unwrap();
    fs::write(music.join("bad.flac"), b"no sound at all").unwrap();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO file (path, size, mtime_ns, added_at) VALUES
                 ('good.flac', 1, 0, 0), ('bad.flac', 1, 0, 0), ('gone.flac', 1, 0, 0);",
        )
    })
    .await
    .unwrap();
    let scan = ScanJob::new(db.clone(), music);
    assert!(scan.check_files());
    for _ in 0..500 {
        if !scan.health().running {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(scan.health().damaged, 1);
    let bad = db.read(|c| {
        let sql = "SELECT group_concat(path) FROM file WHERE read_error IS NOT NULL";
        c.query_row(sql, [], |row| row.get::<_, String>(0))
    });
    assert_eq!(bad.await.unwrap(), "bad.flac");
}

#[tokio::test]
async fn covers_from_a_slow_host_are_kept() {
    let (folder, _db, router) = app("").await;
    let ask = "/api/cover?url=https%3A%2F%2Fslow.test%2Fa";
    let request = Request::get(ask).body(Body::empty()).unwrap();
    let answer = router.clone().oneshot(request).await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()["content-type"], "image/png");
    assert_eq!(
        answer.headers()["cache-control"],
        "private, max-age=31536000, immutable"
    );
    assert_eq!(
        fs::read_dir(folder.path().join("covers")).unwrap().count(),
        1
    );
    // Any other address is not fetched.
    let other = "/api/cover?url=http%3A%2F%2F127.0.0.1%2F";
    assert_eq!(get(&router, other).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_fullest_edition_wins_and_keeps_the_other_edition_accessible() {
    let (folder, db, router) = app(LIBRARY).await;
    db.write(|t| t.execute_batch("UPDATE album SET family_id = 2 WHERE id IN (2,3);
        UPDATE album SET cover_url = 'other.jpg' WHERE id=2;
        INSERT INTO track(id,album_id,artist_credit,title) VALUES (3,3,'Air','A'),(4,3,'Air','B');
        INSERT INTO file(track_id,path,size,mtime_ns,added_at) VALUES (3,'air/a.mp3',1,1,1),(4,'air/b.mp3',1,1,1);")).await.unwrap();
    let list = json(&router, "/api/albums").await;
    assert_eq!(list["total"], 1);
    assert_eq!(list["items"][0]["id"], 3);
    assert_eq!(list["items"][0]["cover_url"], "other.jpg");
    let album = json(&router, "/api/albums/3").await;
    assert_eq!(album["editions"].as_array().unwrap().len(), 2);
    assert_eq!(album["cover_url"], "other.jpg");
    let dir = folder.path().join("music/air");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("cover.jpg"), "GIF89a sample").unwrap();
    assert_eq!(
        get(&router, "/api/albums/3/cover").await,
        (StatusCode::OK, "GIF89a sample".into())
    );
    assert_eq!(
        get(&router, "/api/albums/2/cover").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn playlist_order_survives_renames_and_copies_are_independent() {
    let (_folder, db, router) = app(LIBRARY).await;
    db.write(|tx| {
        tx.execute(
            "UPDATE file SET track_id=2,missing_since=NULL WHERE path='a.flac'",
            [],
        )
    })
    .await
    .unwrap();
    async fn write(router: &Router, method: &str, path: &str, data: Value) -> String {
        let request = Request::builder()
            .uri(path)
            .method(method)
            .header("content-type", "application/json")
            .body(Body::from(data.to_string()))
            .unwrap();
        let (status, text) = send(router, request).await;
        assert!(status.is_success(), "{status} {text}");
        text
    }
    let base = "/api/playlists";
    let one = "/api/playlists/1";
    assert_eq!(
        write(&router, "POST", base, json!({"name":"First"})).await,
        "1"
    );
    write(&router, "PUT", one, json!({"album":2})).await;
    assert_eq!(json(&router, one).await["items"][0]["id"], 2);
    write(&router, "PUT", one, json!({"move":{"track":1,"target":2}})).await;
    write(&router, "PUT", one, json!({"rename":"Morning"})).await;
    db.write(|tx| tx.execute("UPDATE file SET path='new.mp3' WHERE path='a.mp3'", []))
        .await
        .unwrap();
    assert_eq!(json(&router, one).await["items"][0]["path"], "new.mp3");
    assert_eq!(json(&router, base).await["items"][0]["name"], "Morning");
    write(&router, "POST", base, json!({"name":"Copy","copy":1})).await;
    write(&router, "PUT", one, json!({"remove":1})).await;
    assert_eq!(json(&router, one).await["total"], 1);
    write(&router, "DELETE", one, Value::Null).await;
    assert_eq!(json(&router, "/api/playlists/2").await["total"], 2);
    assert_eq!(json(&router, base).await["total"], 1);
}

/// Online pictures by address: `None` is a service that fails.
#[derive(Default)]
struct Gallery {
    pictures: HashMap<&'static str, Option<Vec<u8>>>,
    asked: Mutex<Vec<String>>,
    /// No service can be reached.
    blocked: AtomicBool,
    /// No service answers until this is false.
    stuck: AtomicBool,
}

impl Provider for Gallery {
    fn id(&self) -> &'static str {
        "gallery"
    }

    fn name(&self) -> &'static str {
        "gallery"
    }
}

impl Pictures for Gallery {
    fn picture<'a>(&'a self, url: &'a str) -> Answer<'a, Outcome<Vec<u8>>> {
        self.asked.lock().unwrap().push(url.to_owned());
        let answer = match self.pictures.get(url) {
            Some(Some(bytes)) => Outcome::Results(bytes.clone()),
            Some(None) => Outcome::AccessError(ProviderError::RateLimited),
            None => Outcome::Empty,
        };
        let answer = if self.blocked.load(Ordering::Relaxed) {
            Outcome::AccessError(ProviderError::Unreachable("blocked".into()))
        } else {
            answer
        };
        Box::pin(async move {
            while self.stuck.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            answer
        })
    }

    fn serves(&self, url: &str) -> bool {
        url.starts_with("https://slow.test/") || url.starts_with("https://other.test/")
    }

    fn small(&self, url: &str) -> String {
        url.replace("/big", "/small")
    }
}

fn jpeg(label: &str) -> Vec<u8> {
    [b"\xff\xd8\xff ", label.as_bytes()].concat()
}

fn png(label: &str) -> Vec<u8> {
    [b"\x89PNG\r\n\x1a\n ", label.as_bytes()].concat()
}

/// Two editions of one album, and an album of another family.
const EDITIONS: &str = "
    INSERT INTO artist (id, name, name_key) VALUES (1, 'Tin Harbour Ensemble', 'tin harbour ensemble');
    INSERT INTO album (id, artist_id, title, title_key, kind) VALUES
        (1, 1, 'Night Ferry', 'night ferry', 'album'),
        (2, 1, 'Night Ferry Deluxe', 'night ferry deluxe', 'album'),
        (3, 1, 'Salt Maps', 'salt maps', 'album');
    UPDATE album SET family_id = 1 WHERE id IN (1, 2);
";

struct Wall {
    folder: tempfile::TempDir,
    db: Db,
    router: Router,
    gallery: Arc<Gallery>,
}

impl Wall {
    async fn new(pictures: &[(&'static str, Option<Vec<u8>>)]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let db = Db::open(&folder.path().join("test.db")).unwrap();
        db.write(|tx| tx.execute_batch(EDITIONS)).await.unwrap();
        let gallery = Arc::new(Gallery {
            pictures: pictures.iter().cloned().collect(),
            ..Gallery::default()
        });
        let mut providers = common::no_providers();
        providers.pictures = gallery.clone();
        let router = router(common::app(&db, folder.path(), providers));
        fs::create_dir(folder.path().join("music")).unwrap();
        Self {
            folder,
            db,
            router,
            gallery,
        }
    }

    fn file(&self, path: &str) -> PathBuf {
        let file = self.folder.path().join("music").join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        file
    }

    fn write(&self, path: &str, bytes: &[u8]) {
        fs::write(self.file(path), bytes).unwrap();
    }

    /// A song of the album, with a file that the caller writes, if at all.
    async fn song(&self, album: i64, path: &str) {
        let path = path.to_owned();
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO track (album_id, artist_credit, title, number)
                     VALUES (?1, 'Tin Harbour Ensemble', 'Song', (SELECT count(*) + 1 FROM track))",
                    [album],
                )?;
                tx.execute(
                    "INSERT INTO file (track_id, path, size, mtime_ns, added_at)
                     VALUES (last_insert_rowid(), ?1, 1, 1, 1)",
                    [path],
                )
            })
            .await
            .unwrap();
    }

    /// A song file with these pictures inside it.
    async fn embedded(&self, album: i64, path: &str, pictures: &[(PictureType, Vec<u8>)]) {
        self.paint(path, pictures);
        self.song(album, path).await;
    }

    /// Writes a song file with these pictures inside it.
    fn paint(&self, path: &str, pictures: &[(PictureType, Vec<u8>)]) {
        let file = self.file(path);
        let (name, folder) = (file.file_name().unwrap(), file.parent().unwrap());
        let _ = fs::remove_file(&file);
        common::noise(folder, name.to_str().unwrap(), &["-t", "1"]);
        let mut audio = lofty::read_from_path(&file).unwrap();
        let kind = audio.primary_tag_type();
        audio.insert_tag(Tag::new(kind));
        let tag = audio.primary_tag_mut().unwrap();
        for (kind, bytes) in pictures {
            let picture = Picture::unchecked(bytes.clone())
                .pic_type(*kind)
                .mime_type(MimeType::Jpeg);
            tag.push_picture(picture.build());
        }
        audio.save_to_path(&file, WriteOptions::default()).unwrap();
    }

    async fn online(&self, album: i64, url: &'static str) {
        let sql = "UPDATE album SET cover_url = ?2 WHERE id = ?1";
        self.db
            .write(move |tx| tx.execute(sql, rusqlite::params![album, url]))
            .await
            .unwrap();
    }

    async fn cover(&self, album: i64) -> Response {
        let request = Request::get(format!("/api/albums/{album}/cover"));
        let request = request.body(Body::empty()).unwrap();
        self.router.clone().oneshot(request).await.unwrap()
    }

    /// The type and the bytes of the album's cover.
    async fn shows(&self, album: i64, kind: &str, bytes: &[u8]) {
        let answer = self.cover(album).await;
        assert_eq!(answer.status(), StatusCode::OK, "album {album}");
        assert_eq!(answer.headers()["content-type"], kind);
        assert_eq!(answer.headers()["x-content-type-options"], "nosniff");
        assert_eq!(answer.headers()["cache-control"], "private, max-age=3600");
        let body = to_bytes(answer.into_body(), 20_000_000).await.unwrap();
        assert_eq!(&body[..], bytes, "album {album}");
    }

    async fn shows_nothing(&self, album: i64) {
        let answer = self.cover(album).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "album {album}");
    }
}

#[tokio::test]
async fn a_local_picture_beats_a_broken_online_address() {
    let wall = Wall::new(&[("https://slow.test/broken", None)]).await;
    wall.online(1, "https://slow.test/broken").await;
    wall.song(1, "Tin Harbour Ensemble/Night Ferry/01.mp3")
        .await;
    wall.write(
        "Tin Harbour Ensemble/Night Ferry/folder.jpg",
        &jpeg("local"),
    );
    wall.shows(1, "image/jpeg", &jpeg("local")).await;
    assert!(wall.gallery.asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn picture_files_are_tried_by_name_in_any_case() {
    let wall = Wall::new(&[]).await;
    wall.song(1, "Tin Harbour Ensemble/Night Ferry/01.mp3")
        .await;
    let names = ["Cover.JPG", "cover.png", "FOLDER.jpg", "folder.PNG"];
    for name in names {
        wall.write(
            &format!("Tin Harbour Ensemble/Night Ferry/{name}"),
            &png(name),
        );
    }
    for name in names {
        wall.shows(1, "image/png", &png(name)).await;
        fs::remove_file(wall.file(&format!("Tin Harbour Ensemble/Night Ferry/{name}"))).unwrap();
    }
    wall.shows_nothing(1).await;
}

#[tokio::test]
async fn the_content_decides_the_type_of_a_picture_file() {
    let wall = Wall::new(&[]).await;
    wall.song(1, "Tin Harbour Ensemble/Night Ferry/01.mp3")
        .await;
    wall.write(
        "Tin Harbour Ensemble/Night Ferry/cover.jpg",
        b"<svg>not one of ours</svg>",
    );
    wall.shows_nothing(1).await;
    wall.write(
        "Tin Harbour Ensemble/Night Ferry/folder.png",
        &jpeg("named png"),
    );
    wall.shows(1, "image/jpeg", &jpeg("named png")).await;
}

#[tokio::test]
async fn a_disc_folder_also_looks_in_its_parent() {
    let wall = Wall::new(&[]).await;
    wall.song(1, "Tin Harbour Ensemble/Night Ferry/CD1/01.mp3")
        .await;
    wall.song(1, "Tin Harbour Ensemble/Night Ferry/CD2/01.mp3")
        .await;
    wall.write(
        "Tin Harbour Ensemble/Night Ferry/cover.jpg",
        &jpeg("parent"),
    );
    wall.shows(1, "image/jpeg", &jpeg("parent")).await;
    wall.write(
        "Tin Harbour Ensemble/Night Ferry/CD2/cover.jpg",
        &jpeg("disc"),
    );
    wall.shows(1, "image/jpeg", &jpeg("disc")).await;
    // Only a disc folder does.
    wall.song(3, "Tin Harbour Ensemble/Salt Maps/Live/01.mp3")
        .await;
    wall.write(
        "Tin Harbour Ensemble/Salt Maps/cover.jpg",
        &jpeg("not for it"),
    );
    wall.shows_nothing(3).await;
}

#[tokio::test]
async fn the_root_of_the_music_folder_gives_no_picture() {
    let wall = Wall::new(&[]).await;
    wall.song(1, "01.mp3").await;
    wall.song(3, "CD1/01.mp3").await;
    wall.write("cover.jpg", &jpeg("root"));
    wall.shows_nothing(1).await;
    wall.shows_nothing(3).await;
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_link_that_leaves_the_music_folder_is_not_followed() {
    use std::os::unix::fs::symlink;
    let wall = Wall::new(&[]).await;
    let outside = wall.folder.path().join("private.jpg");
    fs::write(&outside, jpeg("private")).unwrap();
    wall.song(1, "Tin Harbour Ensemble/Night Ferry/01.mp3")
        .await;
    symlink(
        &outside,
        wall.file("Tin Harbour Ensemble/Night Ferry/cover.jpg"),
    )
    .unwrap();
    wall.shows_nothing(1).await;
    // Nor a song file that is such a link.
    wall.embedded(
        2,
        "other/01.mp3",
        &[(PictureType::CoverFront, jpeg("private"))],
    )
    .await;
    let song = wall.folder.path().join("private.mp3");
    fs::rename(wall.file("other/01.mp3"), &song).unwrap();
    symlink(&song, wall.file("other/01.mp3")).unwrap();
    wall.shows_nothing(2).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_front_cover_inside_a_file_is_used() {
    let wall = Wall::new(&[("https://slow.test/a", Some(jpeg("online")))]).await;
    wall.online(1, "https://slow.test/a").await;
    let back = (PictureType::CoverBack, jpeg("back"));
    wall.embedded(
        1,
        "Tin Harbour Ensemble/Night Ferry/01.mp3",
        std::slice::from_ref(&back),
    )
    .await;
    let front = (PictureType::CoverFront, jpeg("front"));
    wall.embedded(1, "Tin Harbour Ensemble/Night Ferry/02.mp3", &[back, front])
        .await;
    wall.shows(1, "image/jpeg", &jpeg("front")).await;
    assert!(wall.gallery.asked.lock().unwrap().is_empty());
    // A picture file comes first.
    wall.write(
        "Tin Harbour Ensemble/Night Ferry/folder.jpg",
        &jpeg("folder"),
    );
    wall.shows(1, "image/jpeg", &jpeg("folder")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn every_kind_of_file_can_hold_the_cover() {
    let wall = Wall::new(&[]).await;
    for (album, name) in [(1, "a/01.flac"), (2, "b/01.m4a"), (3, "c/01.opus")] {
        // MP4 does not say which side of the sleeve a picture shows.
        let front = (PictureType::CoverFront, jpeg(name));
        wall.embedded(album, name, &[front]).await;
        wall.shows(album, "image/jpeg", &jpeg(name)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_inside_a_file_over_5_mb_is_skipped() {
    let wall = Wall::new(&[]).await;
    let mut large = jpeg("large");
    large.resize(5 * 1024 * 1024 + 1, 0);
    wall.embedded(1, "a/01.mp3", &[(PictureType::CoverFront, large)])
        .await;
    wall.shows_nothing(1).await;
    wall.embedded(1, "a/02.mp3", &[(PictureType::CoverFront, jpeg("small"))])
        .await;
    wall.shows(1, "image/jpeg", &jpeg("small")).await;
}

#[tokio::test]
async fn online_covers_come_from_the_album_and_then_its_other_editions() {
    let wall = Wall::new(&[
        ("https://slow.test/own", Some(jpeg("own"))),
        ("https://slow.test/sister", Some(png("sister"))),
        ("https://slow.test/other", Some(jpeg("other family"))),
    ])
    .await;
    wall.online(2, "https://slow.test/sister").await;
    wall.online(3, "https://slow.test/other").await;
    // Served from here, without a redirect.
    wall.shows(1, "image/png", &png("sister")).await;
    wall.online(1, "https://slow.test/own").await;
    wall.shows(1, "image/jpeg", &jpeg("own")).await;
}

#[tokio::test]
async fn a_source_that_fails_is_skipped_and_never_a_bad_gateway() {
    let wall = Wall::new(&[
        ("https://slow.test/down", None),
        ("https://slow.test/page", Some(b"<html>".to_vec())),
        ("https://slow.test/sister", Some(jpeg("sister"))),
    ])
    .await;
    wall.online(1, "https://slow.test/down").await;
    wall.shows_nothing(1).await;
    wall.online(2, "https://slow.test/sister").await;
    wall.shows(1, "image/jpeg", &jpeg("sister")).await;
    wall.online(3, "https://slow.test/page").await;
    wall.shows_nothing(3).await;
    wall.shows_nothing(99).await;
}

#[tokio::test]
async fn an_address_that_no_provider_names_is_not_asked() {
    let wall = Wall::new(&[]).await;
    wall.online(1, "http://127.0.0.1/a.jpg").await;
    wall.shows_nothing(1).await;
    assert!(wall.gallery.asked.lock().unwrap().is_empty());
}

/// A picture too large to be sent in one piece.
fn large(bytes: usize) -> Vec<u8> {
    let mut picture = jpeg("large");
    picture.resize(bytes, 7);
    picture
}

impl Wall {
    /// Asks for the album's cover many times at once.
    fn crowd(&self, album: i64, clients: usize) -> JoinSet<Response> {
        let mut asking = JoinSet::new();
        for _ in 0..clients {
            let router = self.router.clone();
            asking.spawn(async move {
                let request = Request::get(format!("/api/albums/{album}/cover"));
                let request = request.body(Body::empty()).unwrap();
                router.oneshot(request).await.unwrap()
            });
        }
        asking
    }

    /// The first answers, whose pictures nobody has read yet.
    async fn answers(asking: &mut JoinSet<Response>, count: usize) -> Vec<Response> {
        let mut answers = Vec::new();
        for _ in 0..count {
            let answer = timeout(Duration::from_secs(20), asking.join_next()).await;
            answers.push(answer.expect("an answer").unwrap().unwrap());
        }
        answers
    }

    /// Albums 4, 5 and 6, for tests that need more of them.
    async fn more_albums(&self) {
        let sql = "INSERT INTO album (id, artist_id, title, title_key, kind) VALUES
            (4, 1, 'Four', 'four', 'album'), (5, 1, 'Five', 'five', 'album'),
            (6, 1, 'Six', 'six', 'album')";
        self.db.write(|tx| tx.execute(sql, [])).await.unwrap();
    }
}

#[tokio::test]
async fn no_more_than_four_pictures_are_held_and_a_stalled_one_is_ended() {
    let wall = Wall::new(&[]).await;
    let picture = large(4 * 1024 * 1024);
    wall.embedded(1, "a/01.mp3", &[(PictureType::CoverFront, picture.clone())])
        .await;
    let mut asking = wall.crowd(1, 24);
    // Reading a file takes two of the four places, and what it found keeps one.
    let mut held = Wall::answers(&mut asking, 3).await;
    let fourth = timeout(Duration::from_millis(500), asking.join_next()).await;
    assert!(
        fourth.is_err(),
        "a fourth file is read beside three pictures"
    );
    // One that is sent makes room for one more.
    let one = held.pop().unwrap();
    assert_eq!(one.headers()["content-length"], "4194304");
    let sent = to_bytes(one.into_body(), 20_000_000).await.unwrap();
    assert_eq!(&sent[..], &picture[..]);
    held.extend(Wall::answers(&mut asking, 1).await);
    // Nobody reads the others. Each is given up after 30 seconds, and all are
    // answered.
    pause();
    while let Some(answer) = asking.join_next().await {
        held.push(answer.unwrap());
    }
    assert_eq!(held.len(), 23);
    let mut whole = 0;
    for answer in held {
        if let Ok(body) = to_bytes(answer.into_body(), 20_000_000).await {
            assert_eq!(body.len(), picture.len());
            whole += 1;
        }
    }
    assert!((1..=3).contains(&whole), "{whole} were still held");
}

#[tokio::test]
async fn a_slow_reader_that_keeps_reading_gets_the_whole_picture() {
    let wall = Wall::new(&[]).await;
    let picture = large(1024 * 1024);
    wall.embedded(1, "a/01.mp3", &[(PictureType::CoverFront, picture.clone())])
        .await;
    let mut body = wall.cover(1).await.into_body().into_data_stream();
    pause();
    let mut read = Vec::new();
    for _ in 0..3 {
        read.extend_from_slice(&body.next().await.unwrap().unwrap());
        advance(Duration::from_secs(20)).await;
    }
    while let Some(part) = body.next().await {
        read.extend_from_slice(&part.unwrap());
    }
    assert_eq!(read, picture);
}

#[tokio::test]
async fn pictures_on_disk_need_no_slot() {
    let wall = Wall::new(&[
        ("https://slow.test/a", Some(jpeg("online"))),
        // Too large to be kept, so it is held in memory.
        ("https://slow.test/b", Some(large(2 * 1024 * 1024))),
    ])
    .await;
    wall.more_albums().await;
    wall.online(4, "https://slow.test/b").await;
    wall.online(3, "https://slow.test/a").await;
    wall.shows(3, "image/jpeg", &jpeg("online")).await;
    wall.embedded(
        1,
        "a/01.mp3",
        &[(PictureType::CoverFront, large(1024 * 1024))],
    )
    .await;
    wall.song(2, "b/01.mp3").await;
    wall.write("b/folder.jpg", &jpeg("folder"));
    let mut asking = wall.crowd(1, 3);
    let _held = Wall::answers(&mut asking, 3).await;
    let _fetched = wall.cover(4).await;
    // Every slot is taken.
    let both = async {
        wall.shows(2, "image/jpeg", &jpeg("folder")).await;
        wall.shows(3, "image/jpeg", &jpeg("online")).await;
    };
    timeout(Duration::from_secs(10), both).await.unwrap();
    assert_eq!(wall.gallery.asked.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn services_are_asked_for_at_most_two_pictures_at_once() {
    let wall = Wall::new(&[]).await;
    wall.more_albums().await;
    wall.online(3, "https://slow.test/3").await;
    wall.online(4, "https://slow.test/4").await;
    wall.online(5, "https://slow.test/5").await;
    wall.embedded(6, "a/01.mp3", &[(PictureType::CoverFront, jpeg("inside"))])
        .await;
    wall.gallery.stuck.store(true, Ordering::Relaxed);
    let mut asking = wall.crowd(3, 1);
    let (mut four, mut five) = (wall.crowd(4, 1), wall.crowd(5, 1));
    while wall.gallery.asked.lock().unwrap().len() < 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(wall.gallery.asked.lock().unwrap().len(), 2);
    // A picture inside a file still has a slot.
    let picture = jpeg("inside");
    let inside = wall.shows(6, "image/jpeg", &picture);
    timeout(Duration::from_secs(10), inside).await.unwrap();
    wall.gallery.stuck.store(false, Ordering::Relaxed);
    for asking in [&mut asking, &mut four, &mut five] {
        Wall::answers(asking, 1).await;
    }
}

#[tokio::test]
async fn a_fetched_picture_over_5_mb_is_dropped() {
    let most = 5 * 1024 * 1024;
    let wall = Wall::new(&[
        ("https://slow.test/over", Some(large(most + 1))),
        ("https://slow.test/most", Some(large(most))),
    ])
    .await;
    wall.online(3, "https://slow.test/over").await;
    wall.shows_nothing(3).await;
    wall.online(3, "https://slow.test/most").await;
    wall.shows(3, "image/jpeg", &large(most)).await;
}

/// M3-A9, as far as the server goes: the pages still use online addresses.
#[tokio::test(flavor = "multi_thread")]
async fn with_every_image_service_blocked_local_covers_are_still_served() {
    let wall = Wall::new(&[]).await;
    wall.more_albums().await;
    wall.gallery.blocked.store(true, Ordering::Relaxed);
    wall.online(1, "https://slow.test/1").await;
    wall.online(2, "https://slow.test/2").await;
    wall.online(3, "https://slow.test/3").await;
    wall.online(4, "https://slow.test/4").await;
    wall.song(1, "a/01.mp3").await;
    wall.write("a/cover.jpg", &jpeg("folder"));
    wall.embedded(2, "b/01.mp3", &[(PictureType::CoverFront, jpeg("inside"))])
        .await;
    wall.shows(1, "image/jpeg", &jpeg("folder")).await;
    wall.shows(2, "image/jpeg", &jpeg("inside")).await;
    wall.shows_nothing(3).await;
    wall.shows_nothing(4).await;
    wall.shows_nothing(5).await;
}

#[tokio::test]
async fn a_range_that_a_picture_file_does_not_have_is_refused() {
    let wall = Wall::new(&[]).await;
    wall.embedded(1, "a/01.mp3", &[(PictureType::CoverFront, jpeg("inside"))])
        .await;
    wall.write("a/folder.jpg", &jpeg("folder"));
    let request = Request::get("/api/albums/1/cover").header("range", "bytes=1000-");
    let request = request.body(Body::empty()).unwrap();
    let answer = wall.router.clone().oneshot(request).await.unwrap();
    assert_eq!(answer.status(), StatusCode::RANGE_NOT_SATISFIABLE);
}

#[tokio::test(flavor = "multi_thread")]
async fn in_a_folder_of_several_albums_the_picture_inside_the_file_goes_first() {
    let wall = Wall::new(&[]).await;
    wall.more_albums().await;
    for (album, name) in [(1, "one"), (3, "three")] {
        let path = format!("Shared/{name}.mp3");
        wall.embedded(album, &path, &[(PictureType::CoverFront, jpeg(name))])
            .await;
    }
    wall.song(4, "Shared/four.mp3").await;
    wall.write("Shared/folder.jpg", &jpeg("folder"));
    wall.shows(1, "image/jpeg", &jpeg("one")).await;
    wall.shows(3, "image/jpeg", &jpeg("three")).await;
    // The folder's picture is still better than nothing.
    wall.shows(4, "image/jpeg", &jpeg("folder")).await;
    // A disc folder of another album in it counts too.
    wall.embedded(5, "Box/01.mp3", &[(PictureType::CoverFront, jpeg("five"))])
        .await;
    wall.write("Box/folder.jpg", &jpeg("box"));
    wall.shows(5, "image/jpeg", &jpeg("box")).await;
    wall.song(6, "Box/CD1/01.mp3").await;
    wall.shows(5, "image/jpeg", &jpeg("five")).await;
}

#[tokio::test]
async fn an_album_without_a_picture_is_not_read_again_until_a_file_changes() {
    let wall = Wall::new(&[]).await;
    wall.embedded(
        1,
        "a/01.mp3",
        &[(PictureType::CoverFront, large(1024 * 1024))],
    )
    .await;
    wall.embedded(3, "b/01.mp3", &[]).await;
    wall.shows_nothing(3).await;
    let mut asking = wall.crowd(1, 3);
    let held = Wall::answers(&mut asking, 3).await;
    // No file can be read now, and this needs to read none.
    let again = timeout(Duration::from_secs(10), wall.shows_nothing(3)).await;
    again.expect("the files were read again");
    drop(held);
    wall.paint("b/01.mp3", &[(PictureType::CoverFront, jpeg("new"))]);
    wall.shows(3, "image/jpeg", &jpeg("new")).await;
}

/// The player links a song to its album and to that album's artist.
#[tokio::test]
async fn playlist_songs_and_track_results_carry_album_and_artist_ids() {
    let (_folder, db, router) = app(LIBRARY).await;
    // The ids differ from each other, and the song is credited to more than the album's artist.
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO artist (id, name, name_key) VALUES (7, 'The Lanterns', 'the lanterns');
             INSERT INTO album (id, artist_id, title, title_key, kind)
                 VALUES (8, 7, 'Harbour Lights', 'harbour lights', 'album');
             INSERT INTO track (id, album_id, artist_credit, title, number)
                 VALUES (9, 8, 'The Lanterns & Mira Vale', 'Tideline', 1);
             INSERT INTO file (track_id, path, size, mtime_ns, format, added_at)
                 VALUES (9, 'tideline.flac', 1, 1, 'flac', 1);
             INSERT INTO playlist (id, name) VALUES (1, 'Evening');
             INSERT INTO playlist_song (playlist_id, track_id, position) VALUES (1, 9, 1);",
        )
    })
    .await
    .unwrap();
    for path in ["/api/playlists/1", "/api/tracks?search=tideline"] {
        let song = &json(&router, path).await["items"][0];
        assert_eq!(
            (&song["id"], &song["album_id"], &song["artist_id"]),
            (&json!(9), &json!(8), &json!(7)),
            "{path}"
        );
    }
}

/// The player starts a track result within the click, and finds a kept song that has moved.
#[tokio::test]
async fn track_results_carry_a_file_id_and_can_be_asked_for_by_id() {
    let (_folder, db, router) = app(LIBRARY).await;
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO track (id, album_id, artist_credit, title, number)
                 VALUES (9, 3, 'Air', 'Tideline', 1);
             INSERT INTO file (id, track_id, path, size, mtime_ns, format, added_at, missing_since, read_error)
                 VALUES (20, 9, 'gone.flac', 1, 1, 'flac', 1, 5, NULL),
                        (21, 9, 'broken.flac', 1, 1, 'flac', 1, NULL, 'broken'),
                        (22, 9, 'good.flac', 1, 1, 'flac', 1, NULL, NULL);",
        )
    })
    .await
    .unwrap();
    let found = json(&router, "/api/tracks?id=9").await;
    assert_eq!(found["total"], 1);
    let song = &found["items"][0];
    assert_eq!(
        (&song["id"], &song["file_id"], &song["album_id"]),
        (&json!(9), &json!(22), &json!(3))
    );
    assert_eq!(json(&router, "/api/tracks?id=999").await["total"], 0);
}

#[tokio::test]
async fn a_request_that_failed_is_not_repeated_for_five_minutes() {
    let wall = Wall::new(&[("https://slow.test/a", None)]).await;
    wall.online(3, "https://slow.test/a").await;
    wall.shows_nothing(3).await;
    wall.shows_nothing(3).await;
    assert_eq!(wall.gallery.asked.lock().unwrap().len(), 1);
    pause();
    advance(Duration::from_secs(5 * 60 + 1)).await;
    resume();
    wall.shows_nothing(3).await;
    assert_eq!(wall.gallery.asked.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_service_that_cannot_be_reached_is_left_alone_for_a_minute() {
    let wall = Wall::new(&[
        ("https://slow.test/4", Some(jpeg("four"))),
        ("https://other.test/5", Some(jpeg("five"))),
    ])
    .await;
    wall.more_albums().await;
    wall.online(3, "https://slow.test/3").await;
    wall.online(4, "https://slow.test/4").await;
    wall.online(5, "https://other.test/5").await;
    wall.gallery.blocked.store(true, Ordering::Relaxed);
    wall.shows_nothing(3).await;
    wall.shows_nothing(4).await;
    assert_eq!(wall.gallery.asked.lock().unwrap().len(), 1);
    wall.gallery.blocked.store(false, Ordering::Relaxed);
    // Another service is still asked.
    wall.shows(5, "image/jpeg", &jpeg("five")).await;
    pause();
    advance(Duration::from_secs(61)).await;
    resume();
    wall.shows(4, "image/jpeg", &jpeg("four")).await;
}

#[tokio::test]
async fn requests_that_waited_do_not_ask_a_service_that_has_just_failed() {
    let wall = Wall::new(&[]).await;
    wall.more_albums().await;
    for album in [3, 4, 5, 6] {
        let url = format!("https://slow.test/{album}");
        let sql = "UPDATE album SET cover_url = ?2 WHERE id = ?1";
        let row = (album, url);
        wall.db
            .write(move |tx| tx.execute(sql, rusqlite::params![row.0, row.1]))
            .await
            .unwrap();
    }
    wall.gallery.blocked.store(true, Ordering::Relaxed);
    wall.gallery.stuck.store(true, Ordering::Relaxed);
    let mut asking: Vec<_> = [3, 4, 5, 6].map(|album| wall.crowd(album, 1)).into();
    while wall.gallery.asked.lock().unwrap().len() < 2 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    wall.gallery.stuck.store(false, Ordering::Relaxed);
    for asking in &mut asking {
        let answer = Wall::answers(asking, 1).await;
        assert_eq!(answer[0].status(), StatusCode::NOT_FOUND);
    }
    assert_eq!(wall.gallery.asked.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_kept_picture_is_served_while_its_service_fails() {
    let wall = Wall::new(&[("https://slow.test/a", Some(jpeg("kept")))]).await;
    wall.online(3, "https://slow.test/a").await;
    wall.shows(3, "image/jpeg", &jpeg("kept")).await;
    wall.gallery.blocked.store(true, Ordering::Relaxed);
    wall.shows(3, "image/jpeg", &jpeg("kept")).await;
    assert_eq!(wall.gallery.asked.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_card_asks_for_the_small_picture() {
    let wall = Wall::new(&[
        ("https://slow.test/big", Some(jpeg("big"))),
        ("https://slow.test/small", Some(jpeg("small"))),
    ])
    .await;
    wall.online(3, "https://slow.test/big").await;
    let request = Request::get("/api/albums/3/cover?size=small");
    let request = request.body(Body::empty()).unwrap();
    let answer = wall.router.clone().oneshot(request).await.unwrap();
    let body = to_bytes(answer.into_body(), 100).await.unwrap();
    assert_eq!(&body[..], &jpeg("small")[..]);
    wall.shows(3, "image/jpeg", &jpeg("big")).await;
    // A local picture is what it is.
    wall.song(1, "a/01.mp3").await;
    wall.write("a/cover.jpg", &jpeg("local"));
    let small = Request::get("/api/albums/1/cover?size=small");
    let answer = wall
        .router
        .clone()
        .oneshot(small.body(Body::empty()).unwrap());
    let body = to_bytes(answer.await.unwrap().into_body(), 100)
        .await
        .unwrap();
    assert_eq!(&body[..], &jpeg("local")[..]);
}

#[tokio::test]
async fn a_long_address_is_kept_too() {
    let long: &'static str = format!("https://slow.test/{}", "a".repeat(400)).leak();
    let wall = Wall::new(&[(long, Some(jpeg("long")))]).await;
    wall.online(3, long).await;
    wall.shows(3, "image/jpeg", &jpeg("long")).await;
    wall.shows(3, "image/jpeg", &jpeg("long")).await;
    assert_eq!(wall.gallery.asked.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_reader_that_waits_for_two_slots_leaves_the_free_one_to_a_fetch() {
    let wall = Wall::new(&[("https://slow.test/a", Some(jpeg("online")))]).await;
    wall.online(3, "https://slow.test/a").await;
    wall.embedded(
        1,
        "a/01.mp3",
        &[(PictureType::CoverFront, large(1024 * 1024))],
    )
    .await;
    // Three pictures wait to be sent, and a fourth file waits to be read.
    let mut asking = wall.crowd(1, 4);
    let _held = Wall::answers(&mut asking, 3).await;
    let fourth = timeout(Duration::from_millis(500), asking.join_next()).await;
    assert!(fourth.is_err());
    // Less than the 30 seconds after which a stalled picture is given up.
    let picture = jpeg("online");
    let online = wall.shows(3, "image/jpeg", &picture);
    let online = timeout(Duration::from_secs(10), online).await;
    online.expect("the fetch waited behind the reader");
}
