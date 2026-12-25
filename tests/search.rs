//! Finding artists and albums that are not in the library yet.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::Request;
use common::{Links, Reader, Shelf};
use serde_json::{Value, json};
use tower::ServiceExt;
use vibedigger::contracts::Discography;
use vibedigger::db::Db;
use vibedigger::providers::Providers;
use vibedigger::web::router;

/// Air, with two of the ten songs of Moon Safari in the folder.
const LIBRARY: &str = "
    INSERT INTO artist (id, name, name_key) VALUES (1, 'Air', 'air');
    INSERT INTO album (id, artist_id, title, title_key, kind) VALUES
        (1, 1, 'Moon Safari', 'moon safari', 'album');
    INSERT INTO track (id, album_id, artist_credit, title, number, duration_ms) VALUES
        (1, 1, 'Air', 'La femme', 1, 430000), (2, 1, 'Air', 'Sexy Boy', 2, 298000);
    INSERT INTO file (track_id, path, size, mtime_ns, format, duration_ms, added_at) VALUES
        (1, 'a.flac', 1, 1, 'flac', 430000, 1), (2, 'b.flac', 1, 1, 'flac', 298000, 1);";

struct Site {
    _folder: tempfile::TempDir,
    db: Db,
    router: Router,
}

impl Site {
    async fn new(shelves: &[&Arc<Shelf>]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let db = Db::open(&folder.path().join("test.db")).unwrap();
        db.write(|t| t.execute_batch(LIBRARY)).await.unwrap();
        let reader = Arc::new(Reader::default());
        let providers = Providers {
            discographies: shelves
                .iter()
                .map(|&shelf| Arc::clone(shelf) as Arc<dyn Discography>)
                .collect(),
            registry: Arc::new(Links::default()),
            biographers: vec![Arc::clone(&reader) as _],
            similar: Arc::clone(&reader) as _,
            ..common::no_providers()
        };
        let app = common::app(&db, folder.path(), providers);
        Self {
            _folder: folder,
            db,
            router: router(app),
        }
    }

    async fn send(&self, method: &str, path: &str, body: Value) -> Value {
        let request = Request::builder()
            .method(method)
            .uri(format!("/api/{path}"))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let answer = self.router.clone().oneshot(request).await.unwrap();
        assert!(answer.status().is_success(), "{path}: {}", answer.status());
        let body = to_bytes(answer.into_body(), 1_000_000).await.unwrap();
        serde_json::from_slice(&body).unwrap_or_default()
    }

    /// The artist's page once nothing is being read.
    async fn page(&self, artist: &Value) -> Value {
        for _ in 0..500 {
            let page = self
                .send("GET", &format!("artists/{artist}"), Value::Null)
                .await;
            if page["reading"] == false {
                return page;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("the job never finished");
    }
}

fn titles(page: &Value) -> Vec<&str> {
    let cards = page["albums"].as_array().unwrap();
    cards.iter().map(|c| c["title"].as_str().unwrap()).collect()
}

fn names(found: &Value, kind: &str) -> Vec<String> {
    let list = found[kind].as_array().unwrap().iter();
    let name = |hit: &Value| {
        hit["name"]
            .as_str()
            .or(hit["release"]["title"].as_str())
            .map(str::to_owned)
    };
    list.filter_map(name).collect()
}

#[tokio::test]
async fn a_new_artist_is_found_followed_and_has_missing_songs() {
    let one = Arc::new(
        Shelf::new("one")
            .artist("7", "Zero 7", &[("Simple Things", "2001", 12)])
            .songs("7/Simple Things/12", &[("Destiny", 338), ("Home", 1)]),
    );
    let two = Arc::new(Shelf::new("two").artist("70", "Zero 7", &[("Simple Things", "2001", 12)]));
    let site = Site::new(&[&one, &two]).await;
    let found = site.send("GET", "search?text=zero%207", Value::Null).await;
    assert_eq!(found["source"]["id"], "one");
    assert_eq!(names(&found, "artists"), ["Zero 7"]);
    assert_eq!(names(&found, "albums"), ["Simple Things"]);
    assert_eq!(found["artists"][0]["known"], Value::Null);
    // The slower one is not bothered.
    assert_eq!(two.searched.load(Ordering::Relaxed), 0);

    let open = json!({"source": "one", "artist_id": "7"});
    let artist = site.send("POST", "search/open", open.clone()).await["artist"].clone();
    // Opening it again does not add it twice.
    assert_eq!(
        site.send("POST", "search/open", open).await["artist"],
        artist
    );
    let follow = json!({"followed": true});
    site.send("PUT", &format!("artists/{artist}/followed"), follow)
        .await;
    let read = format!("artists/{artist}/releases?even_if_fresh=true");
    site.send("POST", &read, Value::Null).await;
    let page = site.page(&artist).await;
    assert_eq!(
        (titles(&page), &page["followed"]),
        (vec!["Simple Things"], &json!(true))
    );

    let open = json!({"source": "one", "album_id": "7/Simple Things/12"});
    let album = site.send("POST", "search/open", open).await["album"].clone();
    assert_eq!(album, page["albums"][0]["id"]);
    site.send("POST", &format!("albums/{album}/songs"), Value::Null)
        .await;
    let page = site
        .send("GET", &format!("albums/{album}"), Value::Null)
        .await;
    assert_eq!(page["songs"].as_array().unwrap().len(), 2, "{page}");
}

#[tokio::test]
async fn a_namesake_is_asked_about_and_stays_apart() {
    // At the first provider, only the French Air is known.
    let one = Arc::new(Shelf::new("one").artist("fr", "Air", &[("Moon Safari", "1998", 10)]));
    let two = Arc::new(
        Shelf::new("two")
            .artist("fr2", "Air", &[("Moon Safari", "1998", 10)])
            .artist("de", "Air", &[("Lost Ruins", "1977", 6)]),
    );
    let site = Site::new(&[&one, &two]).await;
    let found = site
        .send("GET", "search?text=air&source=two", Value::Null)
        .await;
    assert_eq!(names(&found, "artists"), ["Air", "Air"]);

    let mut open = json!({"source": "two", "album_id": "de/Lost Ruins/6"});
    let asked = site.send("POST", "search/open", open.clone()).await;
    assert_eq!(asked["ask"]["artists"][0]["id"], 1);
    assert_eq!(asked["ask"]["artists"][0]["albums"], 1);
    open["is_new"] = json!(true);
    let album = site.send("POST", "search/open", open).await["album"].clone();
    let page = site
        .send("GET", &format!("albums/{album}"), Value::Null)
        .await;
    let artist = page["artist_id"].clone();
    assert_ne!(artist, 1);

    // The first provider's Air is another one, although it has the name.
    let read = format!("artists/{artist}/releases?even_if_fresh=true");
    site.send("POST", &read, Value::Null).await;
    assert_eq!(titles(&site.page(&artist).await), ["Lost Ruins"]);

    // And the one with files is the same, when the user says so.
    let open = json!({"source": "two", "artist_id": "fr2", "same_as": 1});
    assert_eq!(site.send("POST", "search/open", open).await["artist"], 1);
    let found = site
        .send("GET", "search?text=air&source=two", Value::Null)
        .await;
    assert_eq!(found["artists"][0]["known"], 1);
    assert_eq!(found["artists"][1]["known"], artist);
    // Its album in the folder is known by its title.
    assert_eq!(found["albums"][0]["known"], 1);
}

#[tokio::test]
async fn an_opened_album_stays_when_no_list_has_it() {
    let one = Arc::new(Shelf::new("one").artist("7", "Zero 7", &[("Rare", "2001", 12)]));
    let site = Site::new(&[&one]).await;
    let open = json!({"source": "one", "album_id": "7/Rare/12"});
    let album = site.send("POST", "search/open", open).await["album"].clone();
    let artist = site
        .send("GET", &format!("albums/{album}"), Value::Null)
        .await["artist_id"]
        .clone();
    let source = artist.as_i64().unwrap();
    // The provider lists other albums now.
    site.db
        .write(move |tx| {
            let other = Shelf::new("one").artist("7", "Zero 7", &[("Simple Things", "2001", 12)]);
            vibedigger::library::catalogue::store_releases(
                tx,
                source,
                &other.artists[0].1,
                &["one".into()],
            )
        })
        .await
        .unwrap();
    let page = site.page(&artist).await;
    let mut titles = titles(&page);
    titles.sort_unstable();
    assert_eq!(titles, ["Rare", "Simple Things"]);
}

#[tokio::test]
async fn an_outage_is_not_the_same_as_nothing_found() {
    let one = Arc::new(Shelf::new("one").artist("7", "Zero 7", &[("Simple Things", "2001", 12)]));
    let two = Arc::new(Shelf::new("two"));
    let site = Site::new(&[&one, &two]).await;
    one.set_down(true);
    let found = site.send("GET", "search?text=zero%207", Value::Null).await;
    assert_eq!(found["source"], Value::Null);
    assert_eq!(found["trouble"].as_array().unwrap().len(), 1);
    one.set_down(false);
    let found = site.send("GET", "search?text=nobody", Value::Null).await;
    assert_eq!(found["trouble"], json!([]));
}
