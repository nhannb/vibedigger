//! Songs that nobody shares, from torrents.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Ears, PICTURE, Peers, fake_flac, no_providers, noise};
use rusqlite::types::FromSql;
use vibedigger::contracts::{
    Answer, Outcome, Provider, ProviderError, Torrent, TorrentClient, TorrentFile, TorrentOffer,
    TorrentSearch, TorrentSource, TorrentState,
};
use vibedigger::db::Db;
use vibedigger::jobs::{DownloadJob, NoticeJob, Patience, TorrentPatience};
use vibedigger::library::catalogue;
use vibedigger::library::moves::Folders;
use vibedigger::library::sheet::{Cover, Sheet, write_tags};
use vibedigger::preferences::Preferences;
use vibedigger::providers::{Live, Torrents};

const LIBRARY: &str = "
    INSERT INTO artist (id, name, name_key) VALUES (1, 'Air', 'air');
    INSERT INTO album (id, artist_id, title, title_key, kind, release_date, track_count, source,
                       source_id, songs_checked_at, cover_url)
    VALUES (1, 1, 'Moon Safari', 'moon safari', 'album', '1998', 3, 'x', '1', 1, 'http://c');
    INSERT INTO track (id, album_id, artist_credit, title, number, duration_ms) VALUES
        (11, 1, 'Air', 'La femme d''argent', 1, 10000), (12, 1, 'Air', 'Sexy Boy', 2, 10000),
        (13, 1, 'Air', 'All I Need', 3, 10000);";
const SEXY_BOY: &str = "Air - Moon Safari/02 - Sexy Boy.flac";
const ALL_I_NEED: &str = "Air - Moon Safari/03 - All I Need.flac";
const COVER: &str = "Air - Moon Safari/cover.jpg";
const FIRST: &str = "Air - Moon Safari [FLAC]";
const SECOND: &str = "Air - Moon Safari (1998) [FLAC]";
const IMPORTED: &str = "Air/1998 - Moon Safari/1-02 Sexy Boy.flac";

/// Title, seeders, hash, and the files with where they come from.
type Listed = (String, u32, String, Vec<(PathBuf, String)>);

/// A torrent in the program.
struct Added {
    label: String,
    title: String,
    /// Its files, each with whether it is wanted.
    files: Vec<(PathBuf, String, bool)>,
    is_started: bool,
    ratio: f64,
}

/// Lists torrents and downloads them, all at once.
#[derive(Default)]
struct Swarm {
    listed: Mutex<Vec<Listed>>,
    added: Mutex<Vec<Added>>,
    /// Every request that changes something.
    log: Mutex<Vec<String>>,
    /// Torrents that the user added, by hash.
    others: Mutex<Vec<String>>,
    is_down: Mutex<bool>,
    /// Nobody sends anything.
    is_dead: Mutex<bool>,
    folder: PathBuf,
}

impl Swarm {
    fn list(&self, title: &str, seeders: u32, files: &[(&Path, &str)]) {
        let files = files.iter();
        let files = files.map(|(from, path)| (from.to_path_buf(), (*path).to_owned()));
        let hash = format!("hash of {title}");
        let one = (title.to_owned(), seeders, hash, files.collect());
        self.listed.lock().unwrap().push(one);
    }

    fn up(&self) -> Result<(), ProviderError> {
        if *self.is_down.lock().unwrap() {
            return Err(ProviderError::Unreachable("refused".into()));
        }
        Ok(())
    }

    /// Changes the torrent with this label.
    fn change(&self, label: &str, what: String, change: impl FnOnce(&mut Added)) {
        self.log.lock().unwrap().push(what);
        let mut added = self.added.lock().unwrap();
        let one = added.iter_mut().find(|one| one.label == label).unwrap();
        change(one);
        if one.is_started && !*self.is_dead.lock().unwrap() {
            for (from, path, _) in one.files.iter().filter(|(_, _, is_wanted)| *is_wanted) {
                let to = self.folder.join(label).join(path);
                fs::create_dir_all(to.parent().unwrap()).unwrap();
                if !to.exists() {
                    fs::copy(from, to).unwrap();
                }
            }
        }
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn share(&self) {
        for one in self.added.lock().unwrap().iter_mut() {
            one.ratio = 1.0;
        }
    }
}

impl Provider for Swarm {
    fn id(&self) -> &'static str {
        "swarm"
    }

    fn name(&self) -> &'static str {
        "Swarm"
    }
}

impl TorrentSearch for Swarm {
    fn check(&self) -> Answer<'_, Result<(), ProviderError>> {
        Box::pin(async { Ok(()) })
    }

    fn search<'a>(&'a self, _: &'a str) -> Answer<'a, Outcome<Vec<TorrentOffer>>> {
        let listed = self.listed.lock().unwrap();
        let offers = listed.iter().map(|(title, seeders, hash, _)| TorrentOffer {
            id: title.clone(),
            title: title.clone(),
            indexer: "site".into(),
            size: 300_000_000,
            seeders: Some(*seeders),
            hash: Some(hash.clone()),
            link: title.clone(),
        });
        let offers = offers.collect();
        Box::pin(async move { Outcome::list(Ok(Some(offers))) })
    }

    fn fetch<'a>(&'a self, link: &'a str) -> Answer<'a, Outcome<TorrentSource>> {
        Box::pin(async move { Outcome::Results(TorrentSource::File(link.into())) })
    }
}

impl TorrentClient for Swarm {
    fn check(&self) -> Answer<'_, Result<PathBuf, ProviderError>> {
        Box::pin(async { Ok(self.folder.clone()) })
    }

    fn knows<'a>(&'a self, hash: &'a str) -> Answer<'a, Result<bool, ProviderError>> {
        Box::pin(async move {
            self.up()?;
            Ok(self.others.lock().unwrap().iter().any(|one| one == hash))
        })
    }

    fn add<'a>(
        &'a self,
        source: &'a TorrentSource,
        label: &'a str,
    ) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            self.up()?;
            let TorrentSource::File(title) = source else {
                panic!("a magnet link")
            };
            let title = String::from_utf8(title.clone()).unwrap();
            self.log.lock().unwrap().push(format!("add {title}"));
            let listed = self.listed.lock().unwrap();
            let (_, _, _, files) = listed.iter().find(|one| one.0 == title).unwrap();
            let files = files.iter().cloned();
            self.added.lock().unwrap().push(Added {
                label: label.into(),
                title,
                files: files.map(|(from, path)| (from, path, true)).collect(),
                is_started: false,
                ratio: 0.0,
            });
            Ok(())
        })
    }

    fn find<'a>(&'a self, label: &'a str) -> Answer<'a, Outcome<Torrent>> {
        Box::pin(async move {
            if let Err(error) = self.up() {
                return Outcome::AccessError(error);
            }
            let added = self.added.lock().unwrap();
            let one = added.iter().find(|one| one.label == label);
            one.map_or(Outcome::Empty, |one| {
                Outcome::Results(Torrent {
                    state: if one.is_started {
                        TorrentState::Running
                    } else {
                        TorrentState::Stopped
                    },
                    ratio: one.ratio,
                    folders: vec!["/nowhere".into(), self.folder.join(label)],
                })
            })
        })
    }

    fn files<'a>(&'a self, label: &'a str) -> Answer<'a, Outcome<Vec<TorrentFile>>> {
        Box::pin(async move {
            let added = self.added.lock().unwrap();
            let one = added.iter().find(|one| one.label == label).unwrap();
            let files = one.files.iter().enumerate();
            let files = files.map(|(place, (from, path, is_wanted))| {
                let size = fs::metadata(from).unwrap().len();
                let is_there = self.folder.join(label).join(path).exists();
                TorrentFile {
                    place,
                    path: path.clone(),
                    size,
                    done: if is_there { size } else { 0 },
                    is_wanted: *is_wanted,
                }
            });
            Outcome::list(Ok(Some(files.collect())))
        })
    }

    fn choose<'a>(
        &'a self,
        label: &'a str,
        files: &'a [usize],
        is_wanted: bool,
    ) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            if !files.is_empty() {
                self.change(label, format!("{is_wanted} {files:?}"), |one| {
                    files.iter().for_each(|&file| one.files[file].2 = is_wanted);
                });
            }
            Ok(())
        })
    }

    fn start<'a>(&'a self, label: &'a str) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            self.change(label, "start".into(), |one| one.is_started = true);
            Ok(())
        })
    }

    fn remove<'a>(&'a self, label: &'a str) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            self.up()?;
            let mut added = self.added.lock().unwrap();
            let Some(place) = added.iter().position(|one| one.label == label) else {
                return Ok(());
            };
            let one = added.remove(place);
            // It leaves the folder itself.
            let _ = fs::remove_dir_all(self.folder.join(label).join("Air - Moon Safari"));
            self.log
                .lock()
                .unwrap()
                .push(format!("remove {}", one.title));
            Ok(())
        })
    }
}

struct World {
    root: tempfile::TempDir,
    db: Db,
    peers: Arc<Peers>,
    swarm: Arc<Swarm>,
    job: Arc<DownloadJob>,
    running: tokio::task::JoinHandle<()>,
}

impl World {
    async fn new() -> Self {
        Self::with(TorrentPatience::default()).await
    }

    async fn with(patience: TorrentPatience) -> Self {
        let root = tempfile::tempdir().unwrap();
        for folder in ["music", "downloads", "made", "torrents"] {
            fs::create_dir(root.path().join(folder)).unwrap();
        }
        let db = Db::open(&root.path().join("test.db")).unwrap();
        db.write(|tx| {
            tx.execute_batch(LIBRARY)?;
            catalogue::choose_targets(tx, 1)
        })
        .await
        .unwrap();
        let peers = Peers::new(&root.path().join("downloads"));
        let swarm = Arc::new(Swarm {
            folder: root.path().join("torrents"),
            ..Swarm::default()
        });
        let (job, running) = start(root.path(), &db, Some(&peers), &swarm, patience);
        Self {
            root,
            db,
            peers,
            swarm,
            job,
            running,
        }
    }

    async fn restart(&mut self, peers: bool) {
        self.running.abort();
        let _ = (&mut self.running).await;
        let peers = peers.then_some(&self.peers);
        let patience = TorrentPatience::default();
        (self.job, self.running) = start(self.root.path(), &self.db, peers, &self.swarm, patience);
    }

    async fn ask<T: FromSql + Send + 'static>(&self, sql: &'static str) -> T {
        let answer = self
            .db
            .read(move |c| c.query_row(sql, [], |row| row.get(0)));
        answer.await.unwrap()
    }

    async fn choose(&self, change: impl FnOnce(&mut Preferences) + Send + 'static) {
        let save = self.db.write(move |tx| {
            let mut preferences = Preferences::load(tx)?;
            change(&mut preferences);
            preferences.save(tx)
        });
        save.await.unwrap();
    }

    async fn run(&self, sql: &'static str) {
        self.db.write(move |tx| tx.execute(sql, [])).await.unwrap();
    }

    /// Waits until the statement is true.
    async fn until(&self, sql: &'static str) {
        for _ in 0..600 {
            if self.ask::<bool>(sql).await {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let rows: String = self
            .ask("SELECT group_concat(state || ' ' || coalesce(error, '')) FROM download")
            .await;
        panic!("never true: {sql}\n{rows}\n{:#?}", self.swarm.log());
    }

    async fn until_over(&self) {
        self.until(
            "SELECT count(*) > 0 AND NOT EXISTS (SELECT 1 FROM download
                 WHERE state NOT IN ('done', 'quarantined', 'failed', 'cancelled')) FROM download",
        )
        .await;
    }

    fn flac(&self) -> PathBuf {
        noise(&self.root.path().join("made"), "good.flac", &[])
    }

    /// A file that has the right tags already.
    async fn tagged_flac(&self) -> PathBuf {
        let file = self.flac();
        let sheet = self.db.read(|c| Sheet::of_track(c, 12)).await.unwrap();
        write_tags(&file, &sheet.unwrap(), Some(&Cover(PICTURE.to_vec()))).unwrap();
        file
    }

    /// The file in whichever torrent has it.
    fn torrent(&self, path: &str) -> PathBuf {
        let torrents = fs::read_dir(self.root.path().join("torrents")).unwrap();
        let mut files = torrents.map(|torrent| torrent.unwrap().path().join(path));
        files.find(|file| file.exists()).unwrap_or_default()
    }

    fn song(&self) -> PathBuf {
        self.root.path().join("music").join(IMPORTED)
    }
}

fn start(
    root: &Path,
    db: &Db,
    peers: Option<&Arc<Peers>>,
    swarm: &Arc<Swarm>,
    torrents: TorrentPatience,
) -> (Arc<DownloadJob>, tokio::task::JoinHandle<()>) {
    let mut providers = no_providers();
    if let Some(peers) = peers {
        providers.sharing = Live::new(peers.clone());
    }
    providers.torrents = Live::new(Torrents {
        search: swarm.clone(),
        client: swarm.clone(),
    });
    let ears = Ears::default();
    ears.hear("Air", "Sexy Boy");
    providers.sounds = Some(Arc::new(ears));
    let quick = Duration::from_millis(10);
    let patience = Patience {
        poll: quick,
        outage: quick,
        torrents: TorrentPatience {
            poll: quick,
            ..torrents
        },
        ..Patience::default()
    };
    let folders = Folders {
        music: root.join("music"),
        downloads: root.join("downloads"),
        import: root.join("import"),
    };
    let notices = NoticeJob::new(db.clone(), None);
    let job = DownloadJob::new(db.clone(), folders, providers, notices, patience);
    let running = tokio::spawn(Arc::clone(&job).run());
    (job, running)
}

fn inode(path: &Path) -> u64 {
    fs::metadata(path).unwrap().ino()
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_wanted_song_is_taken_and_the_torrent_keeps_its_file() {
    let world = World::new().await;
    let good = world.flac();
    world.swarm.list(
        FIRST,
        5,
        &[(&good, ALL_I_NEED), (&good, SEXY_BOY), (&good, COVER)],
    );
    world.job.want(12).await.unwrap();
    world.until_over().await;
    assert_eq!(
        world.ask::<String>("SELECT state FROM download").await,
        "done"
    );
    assert_eq!(
        world.ask::<String>("SELECT verify_state FROM file").await,
        "verified"
    );
    let add = format!("add {FIRST}");
    assert_eq!(world.swarm.log(), [&add, "false [0, 2]", "start"]);
    assert!(!world.torrent(ALL_I_NEED).exists());

    // The tags were wrong, so the library has a copy of its own.
    let theirs = world.torrent(SEXY_BOY);
    assert_eq!(fs::read(&theirs).unwrap(), fs::read(&good).unwrap());
    assert_ne!(inode(&theirs), inode(&world.song()));
    assert_eq!(fs::metadata(&theirs).unwrap().nlink(), 1);

    // It goes once it has shared enough, and the song stays.
    world
        .until("SELECT finished_at IS NOT NULL FROM torrent")
        .await;
    assert_eq!(
        world.ask::<String>("SELECT state FROM torrent").await,
        "running"
    );
    world.swarm.share();
    world.until("SELECT state = 'gone' FROM torrent").await;
    assert!(!theirs.exists());
    assert!(world.song().exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_with_the_right_tags_is_linked_and_not_copied() {
    let world = World::new().await;
    let good = world.tagged_flac().await;
    world.swarm.list(FIRST, 5, &[(&good, SEXY_BOY)]);
    world.job.want(12).await.unwrap();
    world.until("SELECT count(*) = 1 FROM file").await;
    assert_eq!(inode(&world.torrent(SEXY_BOY)), inode(&world.song()));

    // After three days it goes, whatever it has shared. The song stays.
    world
        .until("SELECT finished_at IS NOT NULL FROM torrent")
        .await;
    world
        .run("UPDATE torrent SET finished_at = unixepoch() - 71 * 3600")
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        world.ask::<String>("SELECT state FROM torrent").await,
        "running"
    );
    world
        .run("UPDATE torrent SET finished_at = unixepoch() - 72 * 3600")
        .await;
    world.until("SELECT state = 'gone' FROM torrent").await;
    assert_eq!(fs::read(world.song()).unwrap(), fs::read(good).unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn without_limits_a_torrent_is_kept_until_one_is_set() {
    let world = World::new().await;
    world
        .choose(|preferences| {
            preferences.seed_ratio = None;
            preferences.seed_hours = None;
        })
        .await;
    let good = world.flac();
    world.swarm.list(FIRST, 5, &[(&good, SEXY_BOY)]);
    world.job.want(12).await.unwrap();
    world
        .until("SELECT count(*) = 1 FROM torrent WHERE finished_at IS NOT NULL")
        .await;
    world.swarm.share();
    world
        .run("UPDATE torrent SET finished_at = unixepoch() - 1000 * 3600")
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        world.ask::<String>("SELECT state FROM torrent").await,
        "running"
    );

    world
        .choose(|preferences| preferences.seed_ratio = Some(2.0))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        world.ask::<String>("SELECT state FROM torrent").await,
        "running"
    );
    world
        .choose(|preferences| preferences.seed_hours = Some(999))
        .await;
    world.until("SELECT state = 'gone' FROM torrent").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_whole_album_takes_every_file_and_imports_only_the_wanted_song() {
    let world = World::new().await;
    world
        .choose(|preferences| preferences.whole_albums = true)
        .await;
    let good = world.flac();
    world.swarm.list(
        FIRST,
        5,
        &[(&good, ALL_I_NEED), (&good, SEXY_BOY), (&good, COVER)],
    );
    world.job.want(12).await.unwrap();
    world.until_over().await;
    assert_eq!(world.swarm.log(), [&format!("add {FIRST}"), "start"]);
    assert!(world.torrent(ALL_I_NEED).exists());
    assert!(world.torrent(COVER).exists());
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM file").await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn links_can_be_switched_off() {
    let world = World::new().await;
    world.choose(|preferences| preferences.links = false).await;
    let good = world.tagged_flac().await;
    world.swarm.list(FIRST, 5, &[(&good, SEXY_BOY)]);
    world.job.want(12).await.unwrap();
    world.until("SELECT count(*) = 1 FROM file").await;
    assert_ne!(inode(&world.torrent(SEXY_BOY)), inode(&world.song()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_file_is_put_aside_and_the_next_torrent_is_tried() {
    let world = World::with(TorrentPatience {
        taken: 0,
        ..TorrentPatience::default()
    })
    .await;
    let bad = fake_flac(&world.root.path().join("made"));
    let good = world.flac();
    world.swarm.list(FIRST, 50, &[(&bad, SEXY_BOY)]);
    world.swarm.list(SECOND, 5, &[(&good, SEXY_BOY)]);
    // Has the album's name, but not the song.
    world
        .swarm
        .list("Air Moon Safari FLAC", 9, &[(&good, ALL_I_NEED)]);
    world.job.want(12).await.unwrap();
    world.until_over().await;
    assert_eq!(
        world.ask::<String>("SELECT state FROM download").await,
        "done"
    );
    let reason: String = world.ask("SELECT reason FROM quarantine").await;
    assert!(reason.contains("made from a lossy source"), "{reason}");
    let states = "SELECT group_concat(state) FROM
                      (SELECT state FROM torrent_song ORDER BY torrent_id)";
    assert_eq!(world.ask::<String>(states).await, "taken,failed,taken");
    // The torrent had not one song, so it is not kept.
    world
        .until("SELECT state = 'gone' FROM torrent WHERE id = 2")
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_album_needs_one_torrent() {
    let world = World::new().await;
    let good = world.flac();
    world.swarm.list(
        FIRST,
        5,
        &[(&good, SEXY_BOY), (&good, ALL_I_NEED), (&good, COVER)],
    );
    world.job.complete_album(1).await.unwrap();
    world.until_over().await;
    let added = world
        .swarm
        .log()
        .iter()
        .filter(|line| line.starts_with("add"))
        .count();
    assert_eq!(added, 1);
    assert!(!world.torrent(COVER).exists());
    assert!(world.torrent(ALL_I_NEED).exists());
    // The first song is in no torrent, and the last one sounds like another.
    let states = "SELECT group_concat(state) FROM (SELECT state FROM download ORDER BY track_id)";
    assert_eq!(world.ask::<String>(states).await, "failed,done,quarantined");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_torrent_of_the_user_is_never_touched() {
    let world = World::new().await;
    let good = world.flac();
    world.swarm.list(FIRST, 5, &[(&good, SEXY_BOY)]);
    world
        .swarm
        .others
        .lock()
        .unwrap()
        .push(format!("hash of {FIRST}"));
    world.job.want(12).await.unwrap();
    world.until_over().await;
    let error: String = world
        .ask("SELECT state || ': ' || error FROM download")
        .await;
    assert_eq!(error, "failed: Nobody shares it, and no torrent has it");
    assert!(world.swarm.log().is_empty());
    // It is looked for again later.
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM wanted").await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_outage_is_waited_out_also_over_a_restart() {
    let mut world = World::new().await;
    let good = world.flac();
    world.swarm.list(FIRST, 5, &[(&good, SEXY_BOY)]);
    *world.swarm.is_dead.lock().unwrap() = true;
    world.job.want(12).await.unwrap();
    world
        .until("SELECT count(*) = 1 FROM torrent WHERE is_started")
        .await;
    *world.swarm.is_down.lock().unwrap() = true;
    world
        .until("SELECT count(*) = 1 FROM download WHERE error LIKE '%refused%'")
        .await;
    // This time without anybody who shares single songs.
    world.restart(false).await;
    *world.swarm.is_dead.lock().unwrap() = false;
    *world.swarm.is_down.lock().unwrap() = false;
    let label: String = world.ask("SELECT label FROM torrent").await;
    world.swarm.change(&label, "more".into(), |_| {});
    world.until_over().await;
    assert!(world.song().exists());
    let added = world
        .swarm
        .log()
        .iter()
        .filter(|line| line.starts_with("add"))
        .count();
    assert_eq!(added, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_torrent_goes_when_nobody_sends_it_or_wants_it() {
    let impatient = TorrentPatience {
        stalled: -1,
        ..TorrentPatience::default()
    };
    let mut world = World::with(impatient).await;
    let good = world.flac();
    world.swarm.list(FIRST, 5, &[(&good, SEXY_BOY)]);
    *world.swarm.is_dead.lock().unwrap() = true;
    world.job.want(12).await.unwrap();
    world.until_over().await;
    world.until("SELECT state = 'gone' FROM torrent").await;
    let error: String = world.ask("SELECT error FROM torrent").await;
    assert_eq!(error, "Nobody sends the torrent");

    // Without other sources too, and with one that the user cancels.
    world.run("DELETE FROM torrent").await;
    world.restart(false).await;
    world.job.want(12).await.unwrap();
    world
        .until("SELECT count(*) = 1 FROM torrent WHERE is_started")
        .await;
    let id: i64 = world.ask("SELECT max(id) FROM download").await;
    world.job.cancel(id).await.unwrap();
    world.until("SELECT state = 'gone' FROM torrent").await;
    assert!(world.swarm.added.lock().unwrap().is_empty());
    let left = fs::read_dir(world.root.path().join("torrents")).unwrap();
    assert_eq!(left.count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_torrent_that_the_user_removes_is_given_up() {
    let world = World::new().await;
    let good = world.flac();
    world.swarm.list(FIRST, 50, &[(&good, SEXY_BOY)]);
    world.swarm.list(SECOND, 5, &[(&good, SEXY_BOY)]);
    *world.swarm.is_dead.lock().unwrap() = true;
    world.job.want(12).await.unwrap();
    world
        .until("SELECT count(*) = 1 FROM torrent WHERE is_started")
        .await;
    *world.swarm.is_dead.lock().unwrap() = false;
    world.swarm.added.lock().unwrap().clear();
    world.until_over().await;
    assert!(world.song().exists());
    let error: String = world.ask("SELECT error FROM torrent WHERE id = 1").await;
    assert_eq!(error, "The torrent was removed in Swarm");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_user_is_shown_every_torrent_and_why_some_do_not_fit() {
    let world = World::new().await;
    let good = world.flac();
    world
        .swarm
        .list("Air - Talkie Walkie [FLAC]", 9, &[(&good, SEXY_BOY)]);
    world.swarm.list(FIRST, 5, &[(&good, SEXY_BOY)]);
    let found = world.job.torrents_for(1).await.unwrap();
    let shown: Vec<_> = found
        .iter()
        .map(|one| (one.offer.title.as_str(), one.refusal.is_some()))
        .collect();
    assert_eq!(
        shown,
        [(FIRST, false), ("Air - Talkie Walkie [FLAC]", true)]
    );
    // Looking changes nothing.
    assert!(world.swarm.log().is_empty());
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM download").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_picked_torrent_is_used_and_no_other_takes_its_place() {
    let world = World::new().await;
    let good = world.flac();
    // The automatic choice would be the first, with more seeders.
    world
        .swarm
        .list(FIRST, 9, &[(&good, SEXY_BOY), (&good, ALL_I_NEED)]);
    world.swarm.list(SECOND, 1, &[(&good, SEXY_BOY)]);
    world.job.torrents_for(1).await.unwrap();
    let picked = world.job.pick_torrent(1, SECOND).await.unwrap();
    assert_eq!((picked.songs, picked.busy), (3, 0));
    world.until_over().await;
    let added: Vec<String> = world.swarm.log();
    let added: Vec<&String> = added
        .iter()
        .filter(|line| line.starts_with("add"))
        .collect();
    assert_eq!(added, [&format!("add {SECOND}")]);
    let states = "SELECT group_concat(state) FROM (SELECT state FROM download ORDER BY track_id)";
    assert_eq!(world.ask::<String>(states).await, "failed,done,failed");
    // They are looked for again later.
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM wanted").await, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pick_needs_a_list_and_leaves_the_users_torrent_alone() {
    let world = World::new().await;
    let good = world.flac();
    world.swarm.list(FIRST, 5, &[(&good, SEXY_BOY)]);
    assert!(world.job.pick_torrent(1, FIRST).await.is_err());
    world.job.torrents_for(1).await.unwrap();
    world
        .swarm
        .others
        .lock()
        .unwrap()
        .push(format!("hash of {FIRST}"));
    let refused = world.job.pick_torrent(1, FIRST).await.err().unwrap();
    assert_eq!(refused.to_string(), "Swarm has this torrent already");
    assert_eq!(world.ask::<i64>("SELECT count(*) FROM download").await, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_whole_album_excludes_oversized_extras() {
    let world = World::new().await;
    world
        .choose(|p| {
            p.whole_albums = true;
            p.max_mb = 2;
        })
        .await;
    let good = world.flac();
    let large = world.root.path().join("made/large");
    fs::File::create(&large)
        .unwrap()
        .set_len(2_000_001)
        .unwrap();
    world
        .swarm
        .list(FIRST, 5, &[(&good, SEXY_BOY), (&large, ALL_I_NEED)]);
    world.job.want(12).await.unwrap();
    world.until_over().await;
    assert!(world.torrent(SEXY_BOY).exists());
    assert!(!world.torrent(ALL_I_NEED).exists());
}
