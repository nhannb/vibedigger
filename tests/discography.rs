//! Reading discographies from made-up providers, up to the artist's page.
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
    reader: Arc<Reader>,
    router: Router,
}

impl Site {
    async fn new(shelves: &[&Arc<Shelf>], links: Links) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let db = Db::open(&folder.path().join("test.db")).unwrap();
        db.write(|t| t.execute_batch(LIBRARY)).await.unwrap();
        let reader = Arc::new(Reader::default());
        let providers = Providers {
            discographies: shelves
                .iter()
                .map(|&shelf| Arc::clone(shelf) as Arc<dyn Discography>)
                .collect(),
            registry: Arc::new(links),
            biographers: vec![Arc::clone(&reader) as _],
            similar: Arc::clone(&reader) as _,
            ..common::no_providers()
        };
        let app = common::app(&db, folder.path(), providers);
        Self {
            _folder: folder,
            db,
            reader,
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

    /// Reads the discography, and returns the artist's page.
    async fn read(&self) -> Value {
        let path = "artists/1/releases?even_if_fresh=true";
        self.send("POST", path, Value::Null).await;
        self.page().await
    }

    /// The artist's page once nothing is being read.
    async fn page(&self) -> Value {
        for _ in 0..500 {
            let page = self.send("GET", "artists/1", Value::Null).await;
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

fn card<'a>(page: &'a Value, title: &str) -> &'a Value {
    let mut cards = page["albums"].as_array().unwrap().iter();
    cards.find(|card| card["title"] == title).unwrap()
}

#[tokio::test]
async fn the_first_provider_is_the_base_and_the_others_fill_its_gaps() {
    let one = Arc::new(Shelf::new("one").artist(
        "air",
        "Air",
        &[("Moon Safari", "1998", 10), ("Talkie Walkie", "2004", 10)],
    ));
    let two = Arc::new(Shelf::new("two").artist(
        "9",
        "Air",
        &[
            ("Moon Safari", "1998", 10),
            ("Premiers Symptomes", "1997", 7),
        ],
    ));
    let site = Site::new(&[&one, &two], Links::default()).await;
    let page = site.read().await;
    assert_eq!(
        titles(&page),
        ["Talkie Walkie", "Moon Safari", "Premiers Symptomes"]
    );
    let moon = card(&page, "Moon Safari");
    assert_eq!(
        (&moon["id"], &moon["source"], &moon["owned"], &moon["songs"]),
        (&json!(1), &json!("one"), &json!(2), &json!(10)),
        "the album in the folder is the release"
    );
    assert_eq!(card(&page, "Premiers Symptomes")["source"], "two");
    assert_eq!(page["sources"][0]["is_base"], true);
    assert_eq!(page["error"], Value::Null);
}

#[tokio::test]
async fn an_artist_of_the_same_name_adds_nothing() {
    let one = Arc::new(Shelf::new("one").artist("air", "Air", &[("Moon Safari", "1998", 10)]));
    let two = Arc::new(Shelf::new("two").artist(
        "8",
        "Air",
        &[("Air", "1971", 8), ("Greatest Hits", "1980", 12)],
    ));
    let site = Site::new(&[&one, &two], Links::default()).await;
    let page = site.read().await;
    assert_eq!(titles(&page), ["Moon Safari"]);
    assert_eq!(page["sources"][1]["page_url"], Value::Null);
}

#[tokio::test]
async fn the_album_in_the_folder_tells_namesakes_apart() {
    let one = Arc::new(
        Shelf::new("one")
            .artist("big", "Air", &[("Alpha", "1971", 8), ("Beta", "1972", 8)])
            .artist("small", "Air", &[("Moon Safari", "1998", 10)]),
    );
    let site = Site::new(&[&one], Links::default()).await;
    assert_eq!(titles(&site.read().await), ["Moon Safari"]);
}

#[tokio::test]
async fn an_outage_keeps_the_list_and_is_shown() {
    let one = Arc::new(Shelf::new("one").artist(
        "air",
        "Air",
        &[("Moon Safari", "1998", 10), ("Talkie Walkie", "2004", 10)],
    ));
    let two = Arc::new(Shelf::new("two").artist(
        "9",
        "Air",
        &[
            ("Moon Safari", "1998", 10),
            ("Premiers Symptomes", "1997", 7),
        ],
    ));
    let site = Site::new(&[&one, &two], Links::default()).await;
    let before = site.read().await;
    for shelf in [&one, &two] {
        shelf.set_down(true);
        let page = site.read().await;
        assert_eq!(page["albums"], before["albums"], "{} is down", shelf.id);
        let error = page["error"].as_str().unwrap();
        assert!(error.starts_with(shelf.id), "{error}");
        shelf.set_down(false);
    }
    assert_eq!(site.read().await["error"], Value::Null);
}

#[tokio::test]
async fn links_find_an_artist_whom_a_search_would_miss() {
    let one =
        Arc::new(Shelf::new("one").artist("x", "AIR (FR)", &[("Pocket Symphony", "2007", 12)]));
    let links = Links([("mbid-air".to_owned(), vec!["https://one.test/x".to_owned()])].into());
    let site = Site::new(&[&one], links).await;
    assert_eq!(
        titles(&site.read().await),
        ["Moon Safari"],
        "no match by name"
    );
    site.db
        .write(|t| t.execute("UPDATE artist SET mbid = 'mbid-air'", []))
        .await
        .unwrap();
    let page = site.read().await;
    assert_eq!(titles(&page), ["Pocket Symphony", "Moon Safari"]);
    assert_eq!(page["genres"], json!(["downtempo"]));
    assert_eq!(page["sources"][0]["basis"], "linked");
}

#[tokio::test]
async fn a_link_found_on_the_way_makes_the_first_provider_the_base_at_once() {
    let mut one = Shelf::new("one").artist("x", "AIR (FR)", &[("Moon Safari", "1998", 10)]);
    one.artists[0].0.image_url = Some("https://one.test/x.jpg".to_owned());
    let one = Arc::new(one);
    let two = Arc::new(Shelf::new("two").artist("9", "Air", &[("Moon Safari", "1998", 10)]));
    let mut ids = Shelf::new("ids").artist("mbid-air", "Air", &[("Moon Safari", "1998", 10)]);
    ids.uses_mbids = true;
    let links = Links([("mbid-air".to_owned(), vec!["https://one.test/x".to_owned()])].into());
    let site = Site::new(&[&one, &two, &Arc::new(ids)], links).await;
    let page = site.read().await;
    let is_base = |i: usize| page["sources"][i]["is_base"] == true;
    assert_eq!([is_base(0), is_base(1), is_base(2)], [true, false, false]);
    assert_eq!(card(&page, "Moon Safari")["source"], "one");
    assert_eq!(page["image_url"], "https://one.test/x.jpg");
}

#[tokio::test]
async fn a_new_artist_does_not_wait_for_the_slow_providers() {
    let one = Arc::new(Shelf::new("one").artist(
        "air",
        "Air",
        &[("Moon Safari", "1998", 10), ("Talkie Walkie", "2004", 10)],
    ));
    let two = Arc::new(Shelf::new("two").artist(
        "9",
        "Air",
        &[("Moon Safari", "1998", 10), ("Love 2", "2009", 12)],
    ));
    two.is_stuck.store(true, Ordering::Relaxed);
    let site = Site::new(&[&one, &two], Links::default()).await;
    site.send("POST", "artists/1/releases", Value::Null).await;
    let mut page = Value::Null;
    for _ in 0..500 {
        page = site.send("GET", "artists/1", Value::Null).await;
        if titles(&page).len() > 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(titles(&page), ["Talkie Walkie", "Moon Safari"]);
    assert_eq!(page["reading"], true);
    two.is_stuck.store(false, Ordering::Relaxed);
    let page = site.page().await;
    assert_eq!(titles(&page), ["Love 2", "Talkie Walkie", "Moon Safari"]);
}

#[tokio::test]
async fn a_wrong_match_can_be_corrected() {
    let one = Arc::new(
        Shelf::new("one")
            .artist("a", "Air", &[("Alpha", "1971", 8), ("Beta", "1972", 8)])
            .artist("b", "Air", &[("Talkie Walkie", "2004", 10)]),
    );
    let site = Site::new(&[&one], Links::default()).await;
    let owned = "Moon Safari";
    assert_eq!(titles(&site.read().await), ["Beta", "Alpha", owned]);

    let path = "artists/1/candidates?source=one&search=air";
    let found = site.send("GET", path, Value::Null).await;
    assert_eq!(found[1]["page_url"], "https://one.test/b");
    let matches = "artists/1/matches/one";
    site.send("PUT", matches, json!({ "source_id": "b" })).await;
    let page = site.page().await;
    assert_eq!(titles(&page), ["Talkie Walkie", owned]);
    assert_eq!(page["sources"][0]["basis"], "user");

    site.send("PUT", matches, json!({ "source_id": null }))
        .await;
    assert_eq!(titles(&site.page().await), [owned]);
    // Still so after the next reading.
    assert_eq!(titles(&site.read().await), [owned]);
}

/// Two editions, and a compilation that repeats a song of them.
fn editions() -> Arc<Shelf> {
    let plain = ["La femme", "Sexy Boy", "Kelly", "Talisman"].map(|title| (title, 300));
    let mut deluxe = plain.to_vec();
    deluxe.extend([("Jeanne", 200), ("Bossa", 210)]);
    // The lengths in the folder.
    deluxe[0].1 = 430;
    deluxe[1].1 = 298;
    Arc::new(
        Shelf::new("one")
            .artist(
                "air",
                "Air",
                &[
                    ("Moon Safari", "1998", 4),
                    ("Moon Safari (Deluxe Edition)", "2008", 6),
                    ("Twentyears", "2016", 5),
                ],
            )
            .songs("air/Moon Safari/4", &plain)
            .songs("air/Moon Safari (Deluxe Edition)/6", &deluxe)
            .songs(
                "air/Twentyears/5",
                &[("Sexy Boy", 298), ("Playground Love", 210), ("Kelly", 305)],
            ),
    )
}

#[tokio::test]
async fn the_edition_with_files_is_the_one_to_complete() {
    let shelf = editions();
    let site = Site::new(&[&shelf], Links::default()).await;
    let page = site.read().await;
    assert_eq!(titles(&page), ["Twentyears", "Moon Safari"]);
    let moon = card(&page, "Moon Safari");
    assert_eq!(
        (
            &moon["editions"],
            &moon["edition"],
            &moon["songs"],
            &moon["owned"]
        ),
        (&json!(2), &Value::Null, &json!(4), &json!(2)),
        "the files are on the plain edition, so the fuller one does not take its place"
    );
    let twenty = card(&page, "Twentyears");
    assert_eq!(
        (&twenty["owned"], &twenty["elsewhere"]),
        (&json!(0), &json!(1)),
        "Sexy Boy is owned on Moon Safari"
    );

    let path = format!("albums/{}", twenty["id"]);
    let album = site.send("GET", &path, Value::Null).await;
    let sexy_boy = &album["songs"][0]["elsewhere"];
    assert_eq!(
        (&sexy_boy["album"], &sexy_boy["unsure"]),
        (&json!("Moon Safari"), &json!(false))
    );
    assert_eq!(album["songs"][1]["elsewhere"], Value::Null);
}

#[tokio::test]
async fn the_users_choice_of_an_edition_stands() {
    let shelf = editions();
    let site = Site::new(&[&shelf], Links::default()).await;
    site.read().await;
    site.send("PUT", "albums/2/target", Value::Null).await;
    let page = site.read().await;
    assert_eq!(card(&page, "Moon Safari")["songs"], 6);
    site.send("DELETE", "albums/2/target", Value::Null).await;
    assert_eq!(card(&site.page().await, "Moon Safari")["songs"], 4);

    // Without files, the most complete edition is the one to complete.
    site.db
        .write(|tx| tx.execute("DELETE FROM file", []))
        .await
        .unwrap();
    site.send("PUT", "albums/1/target", Value::Null).await;
    site.send("DELETE", "albums/1/target", Value::Null).await;
    assert_eq!(card(&site.page().await, "Moon Safari")["songs"], 6);
}

#[tokio::test]
async fn a_biography_and_similar_artists_are_read_and_kept() {
    let one = Arc::new(Shelf::new("one").artist("air", "Air", &[("Moon Safari", "1998", 10)]));
    let links = ["https://one.test/air", "wiki"].map(str::to_owned).to_vec();
    let site = Site::new(&[&one], Links([("mbid-air".to_owned(), links)].into())).await;
    site.db
        .write(|t| t.execute("UPDATE artist SET mbid = 'mbid-air'", []))
        .await
        .unwrap();

    *site.reader.is_down.lock().unwrap() = true;
    let page = site.read().await;
    assert_eq!(page["about"], Value::Null);
    let error = page["error"].as_str().unwrap();
    assert!(error.starts_with("Biography from reader"), "{error}");
    assert_eq!(page["similar"][0]["name"], "Zero 7");

    // Asked for again, and then kept without asking.
    *site.reader.is_down.lock().unwrap() = false;
    let about = json!({
        "text": "About mbid-air.", "source": "reader", "url": "https://wiki.test/air"
    });
    assert_eq!(site.read().await["about"], about);
    *site.reader.is_down.lock().unwrap() = true;
    let page = site.read().await;
    assert_eq!((&page["about"], &page["error"]), (&about, &Value::Null));

    // A similar artist can be opened, and then the page links there.
    let new = json!({ "name": "Zero 7", "mbid": "mbid-zero" });
    assert_eq!(page["similar"][0]["id"], Value::Null);
    let added = site.send("POST", "artists", new.clone()).await;
    assert_eq!(site.send("POST", "artists", new).await, added);
    assert_eq!(site.page().await["similar"][0]["id"], added["id"]);
}

#[tokio::test]
async fn an_album_that_came_out_again_is_shown_once() {
    let songs = |start: u64, count: u64| -> Vec<(String, u64)> {
        (0..count)
            .map(|n| (format!("Song {}", start + n), 200 + start + n))
            .collect()
    };
    let releases = [
        ("Romanza", "1997-01-01", songs(1, 4)),
        ("Romanza", "2012-01-01", songs(1, 5)),
        // One title for two albums, as Weezer does it.
        ("Air", "1994-01-01", songs(20, 6)),
        ("Air", "2001-01-01", songs(40, 7)),
    ];
    let listed = { releases.iter() }
        .map(|(title, date, songs)| (*title, *date, songs.len() as u32))
        .collect::<Vec<_>>();
    let mut shelf = Shelf::new("first").artist("air", "Air", &listed);
    for (title, _, songs) in &releases {
        let songs: Vec<(&str, u64)> = songs.iter().map(|(t, s)| (t.as_str(), *s)).collect();
        shelf = shelf.songs(&format!("air/{title}/{}", songs.len()), &songs);
    }
    let site = Site::new(&[&Arc::new(shelf)], Links::default()).await;
    let page = site.read().await;
    let count = |title: &str| titles(&page).iter().filter(|t| **t == title).count();
    assert_eq!((count("Romanza"), count("Air")), (1, 2));
    assert_eq!(card(&page, "Romanza")["songs"], 5);
}
