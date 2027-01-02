//! The web API over a small library.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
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
    fs::write(dir.join("cover.jpg"), "sample").unwrap();
    assert_eq!(
        get(&router, "/api/albums/3/cover").await,
        (StatusCode::OK, "sample".into())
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
