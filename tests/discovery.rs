//! Suggestions from what the user plays.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::{Shelf, no_providers};
use vibedigger::contracts::{
    Answer, ArtistRef, ListeningHistory, Outcome, Period, PlayedArtist, Provider, ProviderError,
    SimilarArtist, SimilarArtists,
};
use vibedigger::db::Db;
use vibedigger::jobs::DiscoveryJob;

/// Air has two songs here and Portishead one. Zero 7 is only followed.
const LIBRARY: &str = "
    INSERT INTO artist (id, name, name_key, mbid, followed)
    VALUES (1, 'Air', 'air', 'm-air', 0), (2, 'Portishead', 'portishead', NULL, 0),
           (3, 'Zero 7', 'zero 7', NULL, 1);
    INSERT INTO album (id, artist_id, title, title_key, kind)
    VALUES (1, 1, 'A', 'a', 'album'), (2, 2, 'B', 'b', 'album');
    INSERT INTO track (id, album_id, artist_credit, title)
    VALUES (1, 1, '', 'x'), (2, 1, '', 'y'), (3, 2, '', 'z');
    INSERT INTO file (track_id, path, size, mtime_ns, added_at)
    VALUES (1, '1', 1, 1, 1), (2, '2', 1, 1, 1), (3, '3', 1, 1, 1);";

/// Answers for MusicBrainz ids, and counts the questions.
#[derive(Default)]
struct Likeness {
    rows: HashMap<&'static str, Vec<(&'static str, f64)>>,
    asked: AtomicUsize,
}

impl Provider for Likeness {
    fn id(&self) -> &'static str {
        "likeness"
    }

    fn name(&self) -> &'static str {
        "Likeness"
    }
}

impl SimilarArtists for Likeness {
    fn similar_to<'a>(
        &'a self,
        artist: &'a ArtistRef,
        _limit: usize,
    ) -> Answer<'a, Outcome<Vec<SimilarArtist>>> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        if artist.mbid.as_deref() == Some("m-failed") {
            return Box::pin(async { Outcome::AccessError(ProviderError::RateLimited) });
        }
        let rows = self.rows.get(artist.mbid.as_deref().unwrap());
        let rows = rows
            .into_iter()
            .flatten()
            .map(|&(name, score)| SimilarArtist {
                name: name.into(),
                mbid: Some(format!("m-{name}")),
                score,
            });
        let rows = rows.collect();
        Box::pin(async move { Outcome::list(Ok(Some(rows))) })
    }
}

struct Diary(Mutex<Outcome<Vec<PlayedArtist>>>);

impl Provider for Diary {
    fn id(&self) -> &'static str {
        "diary"
    }

    fn name(&self) -> &'static str {
        "Diary"
    }
}

impl ListeningHistory for Diary {
    fn top_artists(&self, _: Period, _: usize) -> Answer<'_, Outcome<Vec<PlayedArtist>>> {
        let answer = self.0.lock().unwrap().clone();
        Box::pin(async move { answer })
    }
}

#[tokio::test]
async fn suggestions_name_who_led_to_them_and_leave_out_known_artists() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("test.db")).unwrap();
    db.write(|tx| tx.execute_batch(LIBRARY)).await.unwrap();
    let mut likeness = Likeness::default();
    let of_air = vec![("Zero 7", 1.0), ("Röyksopp", 0.8), ("Portishead", 0.7)];
    likeness.rows.insert("m-air", of_air);
    let of_portishead = vec![("Massive Attack", 1.0), ("Röyksopp", 0.5)];
    likeness.rows.insert("m-portishead", of_portishead);
    let likeness = Arc::new(likeness);
    let mut registry = Shelf::new("registry").artist("m-portishead", "Portishead", &[]);
    registry.uses_mbids = true;
    let mut providers = no_providers();
    providers.similar = likeness.clone();
    let mut pictures = Shelf::new("pictures").artist("1", "Röyksopp", &[]);
    pictures.artists[0].0.image_url = Some("portrait".into());
    providers.discographies = vec![Arc::new(registry), Arc::new(pictures)];

    let job = DiscoveryJob::new(db.clone(), providers.clone());
    job.refresh().await.unwrap();
    let found = db.read(DiscoveryJob::load).await.unwrap();
    assert_eq!(
        (found.history.as_str(), found.error),
        ("your library", None)
    );
    let names: Vec<&str> = found.artists.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(names, ["Röyksopp", "Massive Attack"]);
    assert_eq!(
        found.pictures.get("m-Röyksopp").map(String::as_str),
        Some("portrait")
    );
    let because: Vec<&str> = { found.artists[0].because.iter() }
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(because, ["Air", "Portishead"]);
    assert_eq!(found.artists[0].mbid.as_deref(), Some("m-Röyksopp"));
    let shelves: Vec<&str> = found.shelves.iter().map(|one| one.seed.as_str()).collect();
    assert_eq!(shelves, ["Air", "Portishead"]);

    // What was read this month is not asked for again, and somebody who is
    // followed now is no longer suggested.
    job.refresh().await.unwrap();
    assert_eq!(likeness.asked.load(Ordering::Relaxed), 2);
    db.write(|tx| {
        let sql =
            "INSERT INTO artist (name, name_key, followed) VALUES ('Röyksopp', 'röyksopp', 1)";
        tx.execute(sql, [])
    })
    .await
    .unwrap();
    let found = db.read(DiscoveryJob::load).await.unwrap();
    assert_eq!(found.artists.len(), 1);

    // Another history needs only another provider.
    let plays = |name: &str| PlayedArtist {
        name: name.into(),
        mbid: Some("m-portishead".into()),
        plays: 9,
    };
    let diary = Arc::new(Diary(Mutex::new(Outcome::Results(vec![plays(
        "Portishead",
    )]))));
    providers.history = Some(diary.clone());
    let job = DiscoveryJob::new(db.clone(), providers);
    job.refresh().await.unwrap();
    let found = db.read(DiscoveryJob::load).await.unwrap();
    assert_eq!((found.history.as_str(), found.shelves.len()), ("Diary", 1));

    // An outage keeps what is there, and says so.
    *diary.0.lock().unwrap() = Outcome::AccessError(ProviderError::RateLimited);
    job.refresh().await.unwrap();
    let after = db.read(DiscoveryJob::load).await.unwrap();
    assert_eq!(after.artists, found.artists);
    assert!(after.error.unwrap().contains("Diary"));
}

#[tokio::test]
async fn partial_recommendations_still_get_portraits() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("test.db")).unwrap();
    db.write(|tx| tx.execute_batch(LIBRARY)).await.unwrap();
    let mut similar = Likeness::default();
    similar.rows.insert("m-air", vec![("Guest", 1.0)]);
    let mut registry = Shelf::new("registry").artist("m-failed", "Portishead", &[]);
    registry.uses_mbids = true;
    let mut pictures = Shelf::new("pictures").artist("1", "Guest", &[]);
    pictures.artists[0].0.image_url = Some("portrait".into());
    let mut providers = no_providers();
    providers.similar = Arc::new(similar);
    providers.discographies = vec![Arc::new(registry), Arc::new(pictures)];
    DiscoveryJob::new(db.clone(), providers)
        .refresh()
        .await
        .unwrap();
    let result = db.read(DiscoveryJob::load).await.unwrap();
    assert!(result.error.is_some());
    assert_eq!(
        result.pictures.get("m-Guest").map(String::as_str),
        Some("portrait")
    );
}
