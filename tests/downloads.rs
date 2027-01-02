//! Getting a song: from the search to the file in the library.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Ears, Peers, fake_flac, no_providers, noise};
use rusqlite::types::FromSql;
use vibedigger::db::Db;
use vibedigger::jobs::{DownloadJob, NoticeJob, Patience};
use vibedigger::library::moves::{self, Folders};
use vibedigger::library::{catalogue, tags};
use vibedigger::preferences::Preferences;
use vibedigger::providers::Live;

/// Air's album in two editions, and a single that shares its song.
const LIBRARY: &str = "
    INSERT INTO artist (id, name, name_key) VALUES (1, 'Air', 'air');
    INSERT INTO album (id, artist_id, title, title_key, kind, release_date, track_count, source,
                       source_id, songs_checked_at, cover_url)
    VALUES (1, 1, 'Moon Safari', 'moon safari', 'album', '1998-01-16', 2, 'x', '1', 1, 'http://c'),
           (2, 1, 'Moon Safari (Deluxe Edition)', 'moon safari (deluxe edition)', 'album',
            '2008', 3, 'x', '2', 1, 'http://c'),
           (3, 1, 'Sexy Boy', 'sexy boy', 'single', '1998', 1, 'x', '3', 1, NULL);
    INSERT INTO track (id, album_id, artist_credit, title, number, duration_ms) VALUES
        (11, 1, 'Air', 'La femme d''argent', 1, 10000), (12, 1, 'Air', 'Sexy Boy', 2, 10000),
        (21, 2, 'Air', 'La femme d''argent', 1, 10000), (22, 2, 'Air', 'Sexy Boy', 2, 10000),
        (23, 2, 'Air', 'All I Need', 3, 10000), (31, 3, 'Air', 'Sexy Boy', 1, 10000);";
const SEXY_BOY: &str = r"music\Air\Moon Safari\02 - Sexy Boy.flac";
const IMPORTED: &str = "Air/2008 - Moon Safari (Deluxe Edition)/1-02 Sexy Boy.flac";

struct World {
    root: tempfile::TempDir,
    db: Db,
    peers: Arc<Peers>,
    ears: Arc<Ears>,
    job: Arc<DownloadJob>,
    running: tokio::task::JoinHandle<()>,
}

impl World {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        for folder in ["music", "downloads", "made"] {
            fs::create_dir(root.path().join(folder)).unwrap();
        }
        let db = Db::open(&root.path().join("test.db")).unwrap();
        db.write(|tx| {
            tx.execute_batch(LIBRARY)?;
            catalogue::choose_targets(tx, 1)?;
            catalogue::link_songs(tx, 1)
        })
        .await
        .unwrap();
        let peers = Peers::new(&root.path().join("downloads"));
        let ears = Arc::new(Ears::default());
        ears.hear("Air", "Sexy Boy");
        let (job, running) = start(root.path(), &db, &peers, &ears);
        Self {
            root,
            db,
            peers,
            ears,
            job,
            running,
        }
    }

    /// Stops the app without a warning, and starts it again.
    async fn restart(&mut self) {
        self.running.abort();
        let _ = (&mut self.running).await;
        let (db, folders) = (self.db.clone(), folders(self.root.path()));
        tokio::task::spawn_blocking(move || moves::recover(&db, &folders))
            .await
            .unwrap()
            .unwrap();
        (self.job, self.running) = start(self.root.path(), &self.db, &self.peers, &self.ears);
    }

    async fn ask<T: FromSql + Send + 'static>(&self, sql: &'static str) -> T {
        let answer = self
            .db
            .read(move |c| c.query_row(sql, [], |row| row.get(0)));
        answer.await.unwrap()
    }

    /// Waits until the statement is true.
    async fn until(&self, sql: &'static str) {
        for _ in 0..600 {
            if self.ask::<bool>(sql).await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let rows = self.db.read(|c| {
            c.prepare("SELECT state, reason, error FROM download")?
                .query_map([], |r| {
                    Ok(format!(
                        "{} {} {:?}",
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, Option<String>>(2)?
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()
        });
        panic!("never true: {sql}\n{:#?}", rows.await.unwrap());
    }

    async fn until_over(&self) {
        self.until(
            "SELECT count(*) > 0 AND NOT EXISTS (SELECT 1 FROM download
                 WHERE state NOT IN ('done', 'quarantined', 'failed', 'cancelled')) FROM download",
        )
        .await;
    }

    fn flac(&self) -> std::path::PathBuf {
        noise(&self.root.path().join("made"), "good.flac", &[])
    }

    fn music(&self) -> HashSet<String> {
        files(&self.root.path().join("music"))
    }
}

fn folders(root: &Path) -> Folders {
    Folders {
        music: root.join("music"),
        downloads: root.join("downloads"),
        import: root.join("import"),
    }
}

fn start(
    root: &Path,
    db: &Db,
    peers: &Arc<Peers>,
    ears: &Arc<Ears>,
) -> (Arc<DownloadJob>, tokio::task::JoinHandle<()>) {
    let mut providers = no_providers();
    providers.sharing = Live::new(peers.clone());
    providers.sounds = Some(ears.clone());
    let quick = Duration::from_millis(10);
    let patience = Patience {
        poll: quick,
        outage: quick,
        ..Patience::default()
    };
    let notices = NoticeJob::new(db.clone(), None);
    let job = DownloadJob::new(db.clone(), folders(root), providers, notices, patience);
    let running = tokio::spawn(Arc::clone(&job).run());
    (job, running)
}

/// Every file below the folder, relative to it.
fn files(folder: &Path) -> HashSet<String> {
    let mut found = HashSet::new();
    let mut open = vec![folder.to_owned()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else {
                let path = path.strip_prefix(folder).unwrap();
                found.insert(path.to_str().unwrap().to_owned());
            }
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picked_song_arrives_tagged_and_in_its_place() {
    let world = World::new().await;
    world.peers.share("ann", SEXY_BOY, &world.flac());
    // Asked for on the single, it still goes to the edition to complete.
    let id = world.job.search(31).await.unwrap();
    world.until("SELECT state = 'choosing' FROM download").await;
    assert!(world.peers.asked.lock().unwrap().is_empty());
    world.job.pick(id, 0).await.unwrap();
    world.until_over().await;

    assert_eq!(
        world.ask::<String>("SELECT state FROM download").await,
        "done"
    );
    assert_eq!(world.music(), HashSet::from([IMPORTED.to_owned()]));
    let row: String = world
        .ask("SELECT track_id || ' ' || path || ' ' || verify_state FROM file")
        .await;
    assert_eq!(row, format!("22 {IMPORTED} verified"));
    let file = world.root.path().join("music").join(IMPORTED);
    let (_, tags) = tags::read(&file).unwrap();
    assert_eq!(tags.title.as_deref(), Some("Sexy Boy"));
    assert_eq!(tags.album.as_deref(), Some("Moon Safari (Deluxe Edition)"));
    assert_eq!((tags.number, tags.disc), (Some(2), Some(1)));
    let bytes = fs::read(&file).unwrap();
    let has = |part: &[u8]| bytes.windows(part.len()).any(|window| window == part);
    assert!(has(common::PICTURE));
    // Nothing is left behind, here or there.
    assert!(files(&world.root.path().join("downloads")).is_empty());
    assert!(world.peers.transfers.lock().unwrap().is_empty());
    let told = "SELECT path FROM changed_folder";
    let folder = IMPORTED.rsplit_once('/').unwrap().0;
    assert_eq!(world.ask::<String>(told).await, folder);
}

#[tokio::test(flavor = "multi_thread")]
async fn completing_an_album_asks_for_each_song_once() {
    let mut world = World::new().await;
    // Nothing is searched for until all three have asked. After a search that
    // found nothing, asking again would rightly start another one.
    world.running.abort();
    while !world.running.is_finished() {
        tokio::task::yield_now().await;
    }
    // From the smaller edition, and then from the others.
    assert_eq!(world.job.complete_album(1).await.unwrap(), 3);
    world.job.complete_album(2).await.unwrap();
    world.job.complete_album(3).await.unwrap();
    let wanted: String = world
        .ask("SELECT group_concat(track_id) FROM (SELECT track_id FROM wanted ORDER BY 1)")
        .await;
    assert_eq!(wanted, "21,22,23");
    world.restart().await;
    world.until_over().await;
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM download").await, 3);
    // Nobody shares them, so they are searched for again tomorrow.
    let waits = "SELECT min(next_try_at) > unixepoch() + 80000 AND max(tries) = 1 FROM wanted";
    world.until(waits).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_neither_loses_nor_repeats_a_transfer() {
    let mut world = World::new().await;
    world.peers.share("ann", SEXY_BOY, &world.flac());
    world.peers.is_slow.store(true, Ordering::Relaxed);
    world.job.want(12).await.unwrap();
    world.until("SELECT done_bytes = 100 FROM download").await;
    // As if it stopped before it heard the transfer's id.
    world
        .db
        .write(|tx| tx.execute("UPDATE download SET transfer_id = NULL", []))
        .await
        .unwrap();
    world.restart().await;
    world
        .until("SELECT transfer_id IS NOT NULL FROM download")
        .await;
    world.peers.is_slow.store(false, Ordering::Relaxed);
    world.until_over().await;
    assert_eq!(world.peers.asked.lock().unwrap().len(), 1);
    assert_eq!(world.music(), HashSet::from([IMPORTED.to_owned()]));
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_files_are_put_aside_and_the_next_one_is_tried() {
    let world = World::new().await;
    let made = world.root.path().join("made");
    let mp3 = noise(&made, "x.mp3", &["-b:a", "320k"]);
    let long = noise(&made, "long.flac", &["-af", "apad=pad_dur=20"]);
    world
        .peers
        .share("a", r"Air\Sexy Boy.flac", &fake_flac(&made));
    world.peers.share("b", r"Air\02 Sexy Boy.flac", &mp3);
    world.peers.share("c", r"Air\03 Sexy Boy.flac", &long);
    world.peers.share("d", SEXY_BOY, &world.flac());
    world.job.want(12).await.unwrap();
    world.until_over().await;

    assert_eq!(
        world.ask::<String>("SELECT state FROM download").await,
        "done"
    );
    let reasons: String = world
        .ask("SELECT group_concat(reason, '|') FROM (SELECT reason FROM quarantine ORDER BY id)")
        .await;
    let reasons: Vec<&str> = reasons.split('|').collect();
    assert_eq!(reasons.len(), 3, "{reasons:?}");
    assert!(reasons[0].contains("made from a lossy source"));
    assert_eq!(reasons[1], "It says FLAC, but it is MP3");
    assert_eq!(reasons[2], "Wrong length: 0:30 and not 0:10");
    assert_eq!(world.music().len(), 1);
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM wanted").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_song_is_kept_out_until_the_user_says_otherwise() {
    let world = World::new().await;
    world.ears.hear("Metallica", "One");
    world.peers.share("ann", SEXY_BOY, &world.flac());
    world.job.want(12).await.unwrap();
    world.until_over().await;
    let state: String = world
        .ask("SELECT state || ': ' || error FROM download")
        .await;
    assert!(state.starts_with("quarantined: Another"), "{state}");
    assert!(world.music().is_empty());
    let source: String = world.ask("SELECT source FROM quarantine").await;
    assert_eq!(source, format!("ann: {SEXY_BOY}"));

    let id: i64 = world.ask("SELECT id FROM quarantine").await;
    world.job.import_anyway(id).await.unwrap();
    world.until("SELECT count(*) = 1 FROM file").await;
    world.until_over().await;
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM quarantine").await, 0);
    let state: String = world.ask("SELECT verify_state FROM file").await;
    assert_eq!(state, "unverified");
}

/// Where a file goes that takes the place of the one [`own_an_mp3`] puts
/// there: into the folder that the album has (M2-R2).
const REPLACED: &str = "Air/1-02 Sexy Boy.flac";

/// Puts an MP3 into the library as the song.
async fn own_an_mp3(world: &World) {
    let mp3 = noise(
        &world.root.path().join("made"),
        "old.mp3",
        &["-b:a", "192k"],
    );
    let folder = world.root.path().join("music/Air");
    fs::create_dir_all(&folder).unwrap();
    fs::copy(mp3, folder.join("old.mp3")).unwrap();
    world
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO file (id, track_id, path, size, mtime_ns, format, bitrate, added_at)
                 VALUES (5, 22, 'Air/old.mp3', 1, 1, 'mp3', 192, 1);",
            )?;
            Preferences {
                upgrade: true,
                ..Preferences::default()
            }
            .save(tx)
        })
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn an_mp3_makes_way_for_a_flac_and_can_come_back() {
    let world = World::new().await;
    own_an_mp3(&world).await;
    let music = world.root.path().join("music");
    fs::write(music.join("Air/old.lrc"), "[00:01.00] la").unwrap();
    world.peers.share("ann", SEXY_BOY, &world.flac());
    world.job.take_upgrades().await.unwrap();
    world.until_over().await;
    let lyrics = REPLACED.replace(".flac", ".lrc");
    assert_eq!(
        world.music(),
        HashSet::from([REPLACED.to_owned(), lyrics.clone()])
    );
    let old: String = world.ask("SELECT original_path FROM recycled").await;
    assert_eq!(old, "Air/old.mp3");

    // A FLAC is good enough, so nothing more happens.
    world.job.take_upgrades().await.unwrap();
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM download").await, 1);

    let id: i64 = world.ask("SELECT id FROM recycled").await;
    let (db, folders) = (world.db.clone(), folders(world.root.path()));
    tokio::task::spawn_blocking(move || moves::restore(&db, &folders, id))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(world.music().len(), 4);
    for lyrics in [&lyrics, "Air/old.lrc"] {
        let text = fs::read_to_string(music.join(lyrics)).unwrap();
        assert_eq!(text, "[00:01.00] la");
    }
    let track: i64 = world
        .ask("SELECT track_id FROM file WHERE path = 'Air/old.mp3'")
        .await;
    assert_eq!(track, 22);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_is_no_better_or_not_sure_replaces_nothing() {
    let world = World::new().await;
    own_an_mp3(&world).await;
    // Nobody knows this sound.
    world.ears.0.lock().unwrap().clear();
    world.peers.share("ann", SEXY_BOY, &world.flac());
    let made = world.root.path().join("made");
    let same = noise(&made, "same.mp3", &["-b:a", "192k"]);
    world.peers.share("bob", r"Air\Sexy Boy.mp3", &same);
    world.job.take_upgrades().await.unwrap();
    world.until_over().await;
    assert_eq!(world.music(), HashSet::from(["Air/old.mp3".to_owned()]));
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM recycled").await, 0);

    // It is not tried again before its time.
    world.job.take_upgrades().await.unwrap();
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM download").await, 1);
    world
        .db
        .write(|tx| tx.execute("UPDATE track SET attempt_at = attempt_at - 8 * 86400", []))
        .await
        .unwrap();
    world.job.take_upgrades().await.unwrap();
    let count = world.ask::<i64>("SELECT count(*) FROM download").await;
    // The first wait is 7 days, and the second one 14.
    assert_eq!(count, 2);
    world.until_over().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outage_is_waited_out_and_a_cancel_cleans_up() {
    let world = World::new().await;
    world.peers.share("ann", SEXY_BOY, &world.flac());
    world.peers.is_down.store(true, Ordering::Relaxed);
    world.job.want(12).await.unwrap();
    world
        .until("SELECT coalesce(error LIKE 'peers: could not reach%', 0) FROM download")
        .await;
    world.peers.is_slow.store(true, Ordering::Relaxed);
    world.peers.is_down.store(false, Ordering::Relaxed);
    world
        .until("SELECT done_bytes = 100 AND error IS NULL FROM download")
        .await;
    let id: i64 = world.ask("SELECT id FROM download").await;
    world.job.cancel(id).await.unwrap();
    world
        .until("SELECT transfer_id IS NULL FROM download")
        .await;
    assert!(world.peers.transfers.lock().unwrap().is_empty());
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM wanted").await, 0);
    assert!(world.job.cancel(id).await.is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_between_a_move_and_its_record_is_finished() {
    let mut world = World::new().await;
    own_an_mp3(&world).await;
    // The first file arrived and was not recorded. The second never left.
    let music = world.root.path().join("music");
    fs::rename(music.join("Air/old.mp3"), music.join("Air/new.mp3")).unwrap();
    fs::write(music.join("Air/other.mp3"), "x").unwrap();
    world
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO file (id, path, size, mtime_ns, added_at)
                 VALUES (6, 'Air/other.mp3', 1, 1, 1);
                 INSERT INTO file_op (kind, from_path, to_path, state, file_id, created_at) VALUES
                     ('rename', 'music/Air/old.mp3', 'music/Air/new.mp3', 'planned', 5, 1),
                     ('rename', 'music/Air/other.mp3', 'music/Air/b.mp3', 'planned', 6, 1);",
            )
        })
        .await
        .unwrap();
    world.restart().await;
    let paths: String = world
        .ask("SELECT group_concat(path) FROM (SELECT path FROM file ORDER BY id)")
        .await;
    assert_eq!(paths, "Air/new.mp3,Air/other.mp3");
    let states: String = world
        .ask("SELECT group_concat(state) FROM (SELECT state FROM file_op ORDER BY id)")
        .await;
    assert_eq!(states, "done,dropped");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_song_gets_the_extra_tags_that_were_asked_for() {
    let world = World::new().await;
    let save = |tx: &rusqlite::Transaction<'_>| {
        tx.execute(
            r#"UPDATE artist SET genres = '["downtempo","electronic"]'"#,
            [],
        )?;
        let mut preferences = Preferences::load(tx)?;
        preferences.replaygain = true;
        preferences.genres = true;
        preferences.save(tx)
    };
    world.db.write(save).await.unwrap();
    world.peers.share("ann", SEXY_BOY, &world.flac());
    let id = world.job.search(31).await.unwrap();
    world.until("SELECT state = 'choosing' FROM download").await;
    world.job.pick(id, 0).await.unwrap();
    world.until_over().await;

    let file = world.root.path().join("music").join(IMPORTED);
    let bytes = fs::read(&file).unwrap();
    let has = |part: &[u8]| bytes.windows(part.len()).any(|window| window == part);
    assert!(has(b"REPLAYGAIN_TRACK_GAIN=") && has(b"REPLAYGAIN_TRACK_PEAK="));
    assert!(has(b"GENRE=downtempo") && has(b"GENRE=electronic"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replacement_takes_the_place_only_once_it_is_there() {
    let world = World::new().await;
    own_an_mp3(&world).await;
    world.peers.share("ann", SEXY_BOY, &world.flac());
    let id = world.job.replace(5).await.unwrap();
    world.until("SELECT state = 'choosing' FROM download").await;
    // Searching has touched nothing.
    assert_eq!(world.music(), HashSet::from(["Air/old.mp3".to_owned()]));
    // Asking again shows the same search.
    assert_eq!(world.job.replace(5).await.unwrap(), id);

    world.job.pick(id, 0).await.unwrap();
    world.until_over().await;
    assert_eq!(world.music(), HashSet::from([REPLACED.to_owned()]));
    let old: String = world.ask("SELECT original_path FROM recycled").await;
    assert_eq!(old, "Air/old.mp3");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_deleted_song_is_not_fetched_again_until_it_is_back() {
    let world = World::new().await;
    own_an_mp3(&world).await;
    // A replacement that is being picked stops with the delete.
    world.job.replace(5).await.unwrap();
    world.until("SELECT state = 'choosing' FROM download").await;

    let entry = world.job.delete_file(5).await.unwrap().unwrap();
    assert!(world.music().is_empty());
    assert_eq!(
        world.ask::<String>("SELECT state FROM download").await,
        "cancelled"
    );
    // The other two songs are asked for, on this edition and on the other.
    assert_eq!(world.job.complete_album(2).await.unwrap(), 2);
    // The single holds only the deleted song.
    assert_eq!(world.job.complete_album(3).await.unwrap(), 0);
    let wanted = "SELECT count(*) FROM wanted WHERE track_id IN (12, 22, 31)";
    assert_eq!(world.ask::<i64>(wanted).await, 0);

    let (db, folders) = (world.db.clone(), folders(world.root.path()));
    tokio::task::spawn_blocking(move || moves::restore(&db, &folders, entry))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(world.music(), HashSet::from(["Air/old.mp3".to_owned()]));
    let marked = "SELECT count(*) FROM track WHERE deleted_at IS NOT NULL";
    assert_eq!(world.ask::<i64>(marked).await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn balanced_holds_an_unidentified_song_for_review() {
    let world = World::new().await;
    world.ears.0.lock().unwrap().clear();
    world.peers.share("ann", SEXY_BOY, &world.flac());
    let id = world.job.search(31).await.unwrap();
    world.until("SELECT state='choosing' FROM download").await;
    world.job.pick(id, 0).await.unwrap();
    world.until_over().await;
    assert!(world.music().is_empty());
    assert!(
        world
            .ask::<String>("SELECT reason FROM quarantine")
            .await
            .starts_with("Needs review:")
    );

    world
        .db
        .write(|tx| {
            let mut settings = Preferences::load(tx)?;
            settings.verification = vibedigger::preferences::Verification::Strict;
            settings.save(tx)
        })
        .await
        .unwrap();
    let id = world.ask::<i64>("SELECT id FROM quarantine").await;
    assert!(world.job.import_anyway(id).await.is_err());
    assert!(world.music().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn permissive_keeps_an_unidentified_song_marked_unverified() {
    let world = World::new().await;
    world
        .db
        .write(|tx| {
            let mut settings = Preferences::load(tx)?;
            settings.verification = vibedigger::preferences::Verification::Permissive;
            settings.save(tx)
        })
        .await
        .unwrap();
    world.ears.0.lock().unwrap().clear();
    world.peers.share("ann", SEXY_BOY, &world.flac());
    let id = world.job.search(31).await.unwrap();
    world.until("SELECT state='choosing' FROM download").await;
    world.job.pick(id, 0).await.unwrap();
    world.until_over().await;
    assert_eq!(
        world.ask::<String>("SELECT verify_state FROM file").await,
        "unverified"
    );
}
