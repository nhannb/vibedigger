//! Fetching lyrics, with a made-up service.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use common::{no_providers, noise};
use vibedigger::contracts::{
    Answer, Lyrics, LyricsSource, Outcome, Provider, ProviderError, Singing,
};
use vibedigger::db::Db;
use vibedigger::jobs::{LyricsJob, NoticeJob};
use vibedigger::library::lyrics;
use vibedigger::library::moves::Folders;
use vibedigger::library::scan::{Progress, scan};
use vibedigger::library::tidy::{self, Task};

/// Answers with what the test put there, by title.
#[derive(Default)]
struct Singer {
    knows: Mutex<Vec<(String, Outcome<Lyrics>)>>,
    asked: Mutex<Vec<Singing>>,
}

impl Provider for Singer {
    fn id(&self) -> &'static str {
        "singer"
    }

    fn name(&self) -> &'static str {
        "Singer"
    }
}

impl LyricsSource for Singer {
    fn lyrics<'a>(&'a self, song: &'a Singing) -> Answer<'a, Outcome<Lyrics>> {
        self.asked.lock().unwrap().push(song.clone());
        let knows = self.knows.lock().unwrap();
        let answer = knows.iter().find(|(title, _)| *title == song.title);
        let answer = answer.map_or(Outcome::Empty, |(_, answer)| answer.clone());
        Box::pin(async move { answer })
    }
}

struct World {
    _root: tempfile::TempDir,
    db: Db,
    folders: Folders,
    singer: Arc<Singer>,
    job: Arc<LyricsJob>,
}

const TITLES: [&str; 4] = ["Belles", "Kelly", "Remember", "Talisman"];

impl World {
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let folders = Folders {
            music: root.path().join("music"),
            downloads: root.path().join("downloads"),
            import: root.path().join("import"),
        };
        let album = folders.music.join("Air");
        fs::create_dir_all(&album).unwrap();
        for title in TITLES {
            let tag = format!("title={title}");
            let tags = [
                "-metadata",
                &tag,
                "-metadata",
                "artist=Air",
                "-metadata",
                "album=Moon",
            ];
            noise(&album, &format!("{title}.flac"), &tags);
        }
        let db = Db::open(&root.path().join("test.db")).unwrap();
        let (copy, music) = (db.clone(), folders.music.clone());
        let task = move || scan(&copy, &music, false, &Progress::default()).unwrap();
        let report = tokio::task::spawn_blocking(task).await.unwrap();
        assert_eq!(report.added, TITLES.len());
        let singer = Arc::new(Singer::default());
        let mut providers = no_providers();
        providers.lyrics = vec![singer.clone()];
        let notices = NoticeJob::new(db.clone(), None);
        let job = LyricsJob::new(db.clone(), folders.clone(), providers, notices);
        Self {
            _root: root,
            db,
            folders,
            singer,
            job,
        }
    }

    fn knows(&self, title: &str, answer: Outcome<Lyrics>) {
        let mut knows = self.singer.knows.lock().unwrap();
        knows.retain(|(known, _)| known != title);
        knows.push((title.into(), answer));
    }

    async fn want_all(&self) {
        let want = |tx: &rusqlite::Transaction<'_>| {
            let songs: Vec<i64> = { tx.prepare("SELECT id FROM track ORDER BY title")? }
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            songs
                .into_iter()
                .try_for_each(|song| lyrics::want(tx, song))
        };
        self.db.write(want).await.unwrap();
    }

    fn at(&self, name: &str) -> PathBuf {
        self.folders.music.join("Air").join(name)
    }

    async fn states(&self) -> Vec<String> {
        let read = self.db.read(|c| {
            let sql = "SELECT state FROM lyrics JOIN track ON track.id = track_id ORDER BY title";
            c.prepare(sql)?.query_map([], |row| row.get(0))?.collect()
        });
        read.await.unwrap()
    }

    async fn plan(&self) -> (i64, Vec<String>) {
        let plan = self.db.write(|tx| tidy::begin(tx, Task::Lyrics)).await;
        let plan = plan.unwrap();
        let (db, folders) = (self.db.clone(), self.folders.clone());
        let make = move || tidy::make(&db, &folders, plan, Task::Lyrics);
        tokio::task::spawn_blocking(make).await.unwrap().unwrap();
        let paths = self.db.read(move |c| {
            c.prepare("SELECT path FROM plan_change WHERE plan_id = ?1 ORDER BY path")?
                .query_map([plan], |row| row.get(0))?
                .collect()
        });
        (plan, paths.await.unwrap())
    }
}

fn timed(text: &str) -> Outcome<Lyrics> {
    Outcome::Results(Lyrics::Timed(text.into()))
}

#[tokio::test]
async fn lyrics_are_saved_beside_the_song_and_replace_nothing() {
    let world = World::new().await;
    world.knows("Belles", timed("[00:01.00] new"));
    world.knows("Kelly", timed("[00:01.00] Kelly"));
    world.knows(
        "Remember",
        Outcome::Results(Lyrics::Plain("Remember".into())),
    );
    world.knows("Talisman", Outcome::Results(Lyrics::Instrumental));
    fs::write(world.at("Belles.lrc"), "[00:01.00] mine").unwrap();
    world.want_all().await;
    assert!(world.job.work_off().await.unwrap());
    let read = |name: &str| fs::read_to_string(world.at(name)).unwrap();
    assert_eq!(read("Belles.lrc"), "[00:01.00] mine");
    assert_eq!(read("Kelly.lrc"), "[00:01.00] Kelly\n");
    assert_eq!(read("Remember.txt"), "Remember\n");
    assert_eq!(fs::read_dir(world.at("")).unwrap().count(), 7);
    let expected = ["found", "found", "found", "instrumental"];
    assert_eq!(world.states().await, expected);
    {
        let asked = world.singer.asked.lock().unwrap();
        // Nobody was asked about the one that had some.
        assert_eq!(asked.len(), 3);
        assert_eq!((&asked[0].artist[..], &asked[0].album[..]), ("Air", "Moon"));
        assert_eq!(asked[0].duration_ms, 10_000);
    }
    // The media server hears of it.
    let sql = "SELECT path FROM changed_folder";
    let changed = world
        .db
        .read(move |c| c.query_row(sql, [], |row| row.get::<_, String>(0)));
    assert_eq!(changed.await.unwrap(), "Air");
}

#[tokio::test]
async fn an_outage_ends_the_round_and_loses_no_song() {
    let world = World::new().await;
    let down = ProviderError::Unreachable("no route".into());
    world.knows("Belles", Outcome::AccessError(down));
    world.knows("Kelly", timed("[00:01.00] Kelly"));
    world.want_all().await;
    assert!(!world.job.work_off().await.unwrap());
    assert_eq!(world.states().await, ["wanted"; 4]);
    // The next round starts a second later at the earliest. One bad answer does
    // not stop the others.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    let bad = ProviderError::BadResponse("500".into());
    world.knows("Belles", Outcome::AccessError(bad));
    assert!(world.job.work_off().await.unwrap());
    assert_eq!(world.states().await, ["wanted", "found", "none", "none"]);
    assert!(world.at("Kelly.lrc").is_file() && !world.at("Belles.lrc").exists());
}

#[tokio::test]
async fn a_folder_that_cannot_be_written_to_loses_no_song() {
    let world = World::new().await;
    world.knows("Kelly", timed("[00:01.00] Kelly"));
    // Root may write to any folder, so another one stands in the way of the
    // unfinished file.
    let hash = b"Kelly.lrc"
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    let obstacle = world.at(&format!(".vibedigger-part-{hash:016x}"));
    fs::create_dir(&obstacle).unwrap();
    world.want_all().await;
    assert!(!world.job.work_off().await.unwrap());
    assert_eq!(world.states().await, ["none", "wanted", "wanted", "wanted"]);
    assert!(!world.at("Kelly.lrc").exists());
    fs::remove_dir(obstacle).unwrap();
    // The next round starts a second later at the earliest.
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
    assert!(world.job.work_off().await.unwrap());
    assert_eq!(world.states().await, ["none", "found", "none", "none"]);
}

#[tokio::test]
async fn the_task_lists_songs_without_lyrics_and_puts_them_on_the_list() {
    let world = World::new().await;
    fs::write(world.at("Kelly.LRC"), "[00:01.00] mine").unwrap();
    let (plan, listed) = world.plan().await;
    assert_eq!(
        listed,
        ["Air/Belles.flac", "Air/Remember.flac", "Air/Talisman.flac"]
    );
    assert!(world.states().await.is_empty());

    // One got lyrics since, and one is not ticked.
    fs::write(world.at("Belles.txt"), "mine").unwrap();
    let choose = world.db.write(move |tx| {
        let sql = "UPDATE plan_change SET is_chosen = 0 WHERE path LIKE '%Talisman%'";
        tx.execute(sql, [])?;
        tidy::start_applying(tx, plan)
    });
    assert!(choose.await.unwrap());
    let (db, folders) = (world.db.clone(), world.folders.clone());
    let apply = move || tidy::apply(&db, &folders, plan);
    tokio::task::spawn_blocking(apply).await.unwrap().unwrap();
    assert_eq!(world.states().await, ["wanted"]);
    assert!(world.job.work_off().await.unwrap());
    assert_eq!(world.states().await, ["none"]);
    // It was just looked for, so it is not proposed again so soon.
    assert_eq!(world.plan().await.1, ["Air/Talisman.flac"]);
}
