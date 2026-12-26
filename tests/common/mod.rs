//! Providers that answer from memory.
#![allow(dead_code)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vibedigger::config::Config;
use vibedigger::connections::Connections;
use vibedigger::contracts::{
    Answer, ArtistRecord, ArtistRef, ArtistRegistry, Biographer, Biography, Clips, Discography,
    FileSharing, FoundAlbum, FoundArtist, Outcome, Pictures, Provider, ProviderError,
    RecordingRegistry, Release, ReleaseSong, SimilarArtist, SimilarArtists, SoundRegistry,
    Transfer, TransferState,
};
use vibedigger::db::Db;
use vibedigger::jobs::{
    DiscographyJob, DiscoveryJob, DownloadJob, ImportJob, NoticeJob, Patience, ScanJob, TidyJob,
};
use vibedigger::library::moves::Folders;
use vibedigger::providers::{Live, Providers};
use vibedigger::rules::discography::ReleaseKind;
use vibedigger::rules::quality::Quality;
use vibedigger::rules::search::Offer;
use vibedigger::rules::verify::Recording;
use vibedigger::web::{App, Covers};

/// Knows artists by id, and lists what they released.
#[derive(Default)]
pub struct Shelf {
    pub id: &'static str,
    pub uses_mbids: bool,
    pub artists: Vec<(FoundArtist, Vec<Release>)>,
    /// By release id.
    pub songs: HashMap<String, Vec<ReleaseSong>>,
    pub is_down: Mutex<bool>,
    /// Does not answer until this is false.
    pub is_stuck: Arc<AtomicBool>,
    /// How often albums were searched for.
    pub searched: AtomicUsize,
}

impl Shelf {
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }

    /// Adds an artist with releases written as "title, year, songs".
    pub fn artist(mut self, id: &str, name: &str, releases: &[(&str, &str, u32)]) -> Self {
        let artist = FoundArtist {
            id: id.to_owned(),
            name: name.to_owned(),
            image_url: None,
            note: None,
            weight: releases.len() as u64,
        };
        let releases = releases.iter().map(|&(title, date, tracks)| Release {
            source: self.id.to_owned(),
            id: format!("{id}/{title}/{tracks}"),
            title: title.to_owned(),
            kind: if tracks < 4 {
                ReleaseKind::Single
            } else {
                ReleaseKind::Album
            },
            date: Some(date.to_owned()),
            tracks: Some(tracks),
            explicit: None,
            cover_url: None,
            also: Vec::new(),
        });
        self.artists.push((artist, releases.collect()));
        self
    }

    /// Gives a release its songs, each with its length in seconds.
    pub fn songs(mut self, release: &str, songs: &[(&str, u64)]) -> Self {
        let songs = (1..)
            .zip(songs)
            .map(|(number, &(title, seconds))| ReleaseSong {
                disc: 1,
                number,
                title: title.to_owned(),
                artist: "Air".to_owned(),
                duration_ms: Some(seconds * 1000),
                recording_mbid: None,
                isrc: None,
            });
        self.songs.insert(release.to_owned(), songs.collect());
        self
    }

    pub fn set_down(&self, is_down: bool) {
        *self.is_down.lock().unwrap() = is_down;
    }

    fn albums(&self) -> Vec<FoundAlbum> {
        let artists = self.artists.iter();
        let albums = artists.flat_map(|(artist, releases)| {
            releases.iter().map(|release| FoundAlbum {
                artist_id: artist.id.clone(),
                artist: artist.name.clone(),
                release: release.clone(),
                edition: None,
            })
        });
        albums.collect()
    }

    fn answer<T: Send + 'static>(&self, found: Option<T>) -> Answer<'_, Outcome<T>> {
        let answer = if *self.is_down.lock().unwrap() {
            Outcome::AccessError(ProviderError::RateLimited)
        } else {
            found.map_or(Outcome::Empty, Outcome::Results)
        };
        Box::pin(async move {
            while self.is_stuck.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            answer
        })
    }
}

impl Provider for Shelf {
    fn id(&self) -> &'static str {
        self.id
    }

    fn name(&self) -> &'static str {
        self.id
    }
}

impl Discography for Shelf {
    fn has_portraits(&self) -> bool {
        self.id == "pictures"
    }
    fn uses_mbids(&self) -> bool {
        self.uses_mbids
    }

    /// Finds everybody, as a loose search does.
    fn search_artists<'a>(&'a self, _name: &'a str) -> Answer<'a, Outcome<Vec<FoundArtist>>> {
        let artists: Vec<_> = self.artists.iter().map(|(a, _)| a.clone()).collect();
        self.answer(Some(artists).filter(|list| !list.is_empty()))
    }

    /// Finds every album, too.
    fn search_albums<'a>(
        &'a self,
        _title: &'a str,
        _artist: Option<&'a str>,
    ) -> Answer<'a, Outcome<Vec<FoundAlbum>>> {
        self.searched.fetch_add(1, Ordering::Relaxed);
        self.answer(Some(self.albums()).filter(|list| !list.is_empty()))
    }

    fn release<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<FoundAlbum>> {
        let mut albums = self.albums().into_iter();
        self.answer(albums.find(|album| album.release.id == release_id))
    }

    fn artist<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<FoundArtist>> {
        let found = self.artists.iter().find(|(a, _)| a.id == artist_id);
        self.answer(found.map(|(a, _)| a.clone()))
    }

    fn releases<'a>(&'a self, artist_id: &'a str) -> Answer<'a, Outcome<Vec<Release>>> {
        let found = self.artists.iter().find(|(a, _)| a.id == artist_id);
        self.answer(found.map(|(_, r)| r.clone()).filter(|r| !r.is_empty()))
    }

    fn songs<'a>(&'a self, release_id: &'a str) -> Answer<'a, Outcome<Vec<ReleaseSong>>> {
        self.answer(self.songs.get(release_id).cloned())
    }

    fn artist_page(&self, artist_id: &str) -> String {
        format!("https://{}.test/{artist_id}", self.id)
    }

    fn artist_id_in(&self, url: &str) -> Option<String> {
        let id = url.strip_prefix(&format!("https://{}.test/", self.id))?;
        Some(id.to_owned())
    }
}

/// Knows the links of each MusicBrainz id.
#[derive(Default)]
pub struct Links(pub HashMap<String, Vec<String>>);

impl Provider for Links {
    fn id(&self) -> &'static str {
        "links"
    }

    fn name(&self) -> &'static str {
        "links"
    }
}

impl ArtistRegistry for Links {
    fn look_up<'a>(&'a self, mbid: &'a str) -> Answer<'a, Outcome<ArtistRecord>> {
        let record = self.0.get(mbid).map(|links| ArtistRecord {
            genres: vec!["downtempo".to_owned()],
            links: links.clone(),
            aliases: Vec::new(),
        });
        Box::pin(async move { record.map_or(Outcome::Empty, Outcome::Results) })
    }
}

/// Knows everybody whose links say "wiki", and that Zero 7 sounds like them.
#[derive(Default)]
pub struct Reader {
    pub is_down: Mutex<bool>,
}

impl Provider for Reader {
    fn id(&self) -> &'static str {
        "reader"
    }

    fn name(&self) -> &'static str {
        "reader"
    }
}

impl Biographer for Reader {
    fn about<'a>(&'a self, mbid: &'a str, links: &'a [String]) -> Answer<'a, Outcome<Biography>> {
        let answer = if *self.is_down.lock().unwrap() {
            Outcome::AccessError(ProviderError::RateLimited)
        } else if links.iter().any(|link| link == "wiki") {
            Outcome::Results(Biography {
                text: format!("About {mbid}."),
                url: "https://wiki.test/air".to_owned(),
            })
        } else {
            Outcome::Empty
        };
        Box::pin(async move { answer })
    }
}

impl SimilarArtists for Reader {
    fn similar_to<'a>(
        &'a self,
        _artist: &'a ArtistRef,
        _limit: usize,
    ) -> Answer<'a, Outcome<Vec<SimilarArtist>>> {
        let zero_7 = SimilarArtist {
            name: "Zero 7".to_owned(),
            mbid: Some("mbid-zero".to_owned()),
            score: 1.0,
        };
        Box::pin(async move { Outcome::Results(vec![zero_7]) })
    }
}

impl RecordingRegistry for Links {
    fn other_titles<'a>(&'a self, _mbid: &'a str) -> Answer<'a, Outcome<Vec<String>>> {
        Box::pin(async { Outcome::Empty })
    }
}

/// One small PNG for every address.
pub struct Painter;

pub const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\n not much of a picture";

impl Provider for Painter {
    fn id(&self) -> &'static str {
        "painter"
    }

    fn name(&self) -> &'static str {
        "painter"
    }
}

impl Pictures for Painter {
    fn picture<'a>(&'a self, _url: &'a str) -> Answer<'a, Outcome<Vec<u8>>> {
        Box::pin(async { Outcome::Results(PICTURE.to_vec()) })
    }

    fn is_slow(&self, url: &str) -> bool {
        url.starts_with("https://slow.test/")
    }
}

/// Has a clip of every song but "One".
impl Clips for Painter {
    fn clip<'a>(&'a self, song: &'a ReleaseSong) -> Answer<'a, Outcome<String>> {
        let clip = match song.title.as_str() {
            "One" => Outcome::Empty,
            "Two" => Outcome::AccessError(ProviderError::RateLimited),
            title => Outcome::Results(format!("https://clips.test/{}.mp3", title.len())),
        };
        Box::pin(async move { clip })
    }
}

/// Nobody to ask, for tests that fill in what they need.
pub fn no_providers() -> Providers {
    Providers {
        discographies: Vec::new(),
        editions: Vec::new(),
        registry: Arc::new(Links::default()),
        biographers: Vec::new(),
        similar: Arc::new(Reader::default()),
        recordings: Arc::new(Links::default()),
        pictures: Arc::new(Painter),
        clips: Arc::new(Painter),
        lyrics: Vec::new(),
        sharing: Live::default(),
        torrents: Live::default(),
        sounds: None,
        media_server: None,
        history: None,
    }
}

/// The app over a test's folder, without its background work.
pub fn app(db: &Db, root: &Path, providers: Providers) -> App {
    let folders = Folders {
        music: root.join("music"),
        downloads: root.join("downloads"),
        import: root.join("import"),
    };
    let covers = Covers::new(root.join("covers"), Arc::clone(&providers.pictures));
    let notices = NoticeJob::new(db.clone(), None);
    let patience = Patience::default();
    let downloads = DownloadJob::new(
        db.clone(),
        folders.clone(),
        providers.clone(),
        Arc::clone(&notices),
        patience,
    );
    let discovery = DiscoveryJob::new(db.clone(), providers.clone());
    let imports = ImportJob::new(db.clone(), providers.clone(), Arc::clone(&downloads));
    let connections = Arc::new(Connections::new(&Config::default(), db.clone(), &providers));
    let discography = DiscographyJob::new(db.clone(), providers);
    App {
        db: db.clone(),
        scan: ScanJob::new(db.clone(), root.join("music")),
        tidy: TidyJob::new(db.clone(), folders, Arc::clone(&discography), notices),
        discography,
        password: None,
        discovery,
        downloads,
        imports,
        connections,
        covers,
    }
}

/// People who share files, and a downloads folder where these arrive.
pub struct Peers {
    pub downloads: PathBuf,
    /// Each offer with the file that is behind it.
    pub shared: Mutex<Vec<(Offer, PathBuf)>>,
    /// Every file that was asked for, in order.
    pub asked: Mutex<Vec<String>>,
    pub searches: Mutex<Vec<String>>,
    pub transfers: Mutex<Vec<(String, String, Transfer)>>,
    /// Transfers stay half done while this is true.
    pub is_slow: AtomicBool,
    pub is_down: AtomicBool,
}

impl Peers {
    pub fn new(downloads: &Path) -> Arc<Self> {
        Arc::new(Self {
            downloads: downloads.to_owned(),
            shared: Mutex::default(),
            asked: Mutex::default(),
            searches: Mutex::default(),
            transfers: Mutex::default(),
            is_slow: AtomicBool::new(false),
            is_down: AtomicBool::new(false),
        })
    }

    pub fn share(&self, user: &str, path: &str, file: &Path) {
        let ending = path.rsplit('.').next().unwrap();
        let offer = Offer {
            user: user.to_owned(),
            path: path.to_owned(),
            size: fs::metadata(file).unwrap().len(),
            quality: Quality {
                format: ending.to_owned(),
                bitrate: (ending == "mp3").then_some(320),
                sample_rate: None,
                bit_depth: None,
            },
            seconds: None,
            is_locked: false,
            has_free_slot: true,
            queue: self.shared.lock().unwrap().len() as u64,
            speed: 1,
        };
        let mut shared = self.shared.lock().unwrap();
        shared.push((offer, file.to_owned()));
    }

    fn deliver(&self, path: &str) {
        let shared = self.shared.lock().unwrap();
        let (_, file) = shared.iter().find(|(o, _)| o.path == path).unwrap();
        let mut parts = path.rsplit('\\');
        let (name, folder) = (parts.next().unwrap(), parts.next().unwrap());
        fs::create_dir_all(self.downloads.join(folder)).unwrap();
        fs::copy(file, self.downloads.join(folder).join(name)).unwrap();
    }

    fn reach(&self) -> Result<(), ProviderError> {
        if self.is_down.load(Ordering::Relaxed) {
            Err(ProviderError::Unreachable("connection refused".into()))
        } else {
            Ok(())
        }
    }
}

impl Provider for Peers {
    fn id(&self) -> &'static str {
        "peers"
    }

    fn name(&self) -> &'static str {
        "peers"
    }
}

impl FileSharing for Peers {
    fn check(&self) -> Answer<'_, Result<(), ProviderError>> {
        Box::pin(async { self.reach() })
    }

    fn search<'a>(&'a self, _id: &'a str, text: &'a str) -> Answer<'a, Outcome<Vec<Offer>>> {
        Box::pin(async move {
            if let Err(error) = self.reach() {
                return Outcome::AccessError(error);
            }
            self.searches.lock().unwrap().push(text.to_owned());
            let shared = self.shared.lock().unwrap();
            Outcome::list(Ok(Some(shared.iter().map(|(o, _)| o.clone()).collect())))
        })
    }

    fn drop_search<'a>(&'a self, _id: &'a str) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async { Ok(()) })
    }

    fn request<'a>(
        &'a self,
        user: &'a str,
        path: &'a str,
        _size: u64,
    ) -> Answer<'a, Result<Option<String>, ProviderError>> {
        Box::pin(async move {
            self.reach()?;
            self.asked.lock().unwrap().push(path.to_owned());
            let mut transfers = self.transfers.lock().unwrap();
            let id = format!("t{}", self.asked.lock().unwrap().len());
            let transfer = Transfer {
                id: id.clone(),
                state: TransferState::Waiting(Some(1)),
                done: 0,
            };
            transfers.push((user.to_owned(), path.to_owned(), transfer));
            Ok(Some(id))
        })
    }

    fn find_transfer<'a>(
        &'a self,
        user: &'a str,
        path: &'a str,
        _since: i64,
    ) -> Answer<'a, Outcome<Transfer>> {
        Box::pin(async move {
            if let Err(error) = self.reach() {
                return Outcome::AccessError(error);
            }
            let transfers = self.transfers.lock().unwrap();
            let found = transfers.iter().find(|(u, p, _)| u == user && p == path);
            found.map_or(Outcome::Empty, |(.., t)| Outcome::Results(t.clone()))
        })
    }

    fn transfer<'a>(&'a self, _user: &'a str, id: &'a str) -> Answer<'a, Outcome<Transfer>> {
        Box::pin(async move {
            if let Err(error) = self.reach() {
                return Outcome::AccessError(error);
            }
            let mut transfers = self.transfers.lock().unwrap();
            let Some((_, path, transfer)) = transfers.iter_mut().find(|(.., t)| t.id == id) else {
                return Outcome::Empty;
            };
            if self.is_slow.load(Ordering::Relaxed) {
                transfer.state = TransferState::Running;
                transfer.done = 100;
            } else if transfer.state != TransferState::Finished {
                self.deliver(path);
                transfer.state = TransferState::Finished;
            }
            Outcome::Results(transfer.clone())
        })
    }

    fn drop_transfer<'a>(
        &'a self,
        _user: &'a str,
        id: &'a str,
    ) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            self.reach()?;
            self.transfers.lock().unwrap().retain(|(.., t)| t.id != id);
            Ok(())
        })
    }
}

/// Hears the same recordings in every file.
#[derive(Default)]
pub struct Ears(pub Mutex<Vec<Recording>>);

impl Ears {
    pub fn hear(&self, artist: &str, title: &str) {
        *self.0.lock().unwrap() = vec![Recording {
            id: "a".into(),
            title: title.into(),
            artist: artist.into(),
            score: Some(0.98),
            ..Recording::default()
        }];
    }
}

impl Provider for Ears {
    fn id(&self) -> &'static str {
        "ears"
    }

    fn name(&self) -> &'static str {
        "ears"
    }
}

impl SoundRegistry for Ears {
    fn check(&self) -> Answer<'_, Result<(), ProviderError>> {
        Box::pin(async { Ok(()) })
    }

    fn identify<'a>(
        &'a self,
        fingerprint: &'a str,
        _seconds: u32,
    ) -> Answer<'a, Outcome<Vec<Recording>>> {
        assert!(fingerprint.len() > 10, "{fingerprint}");
        let heard = self.0.lock().unwrap().clone();
        Box::pin(async move { Outcome::list(Ok(Some(heard))) })
    }
}

/// Ten seconds of noise, made by ffmpeg with these arguments.
pub fn noise(folder: &Path, name: &str, args: &[&str]) -> PathBuf {
    let file = folder.join(name);
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg("anoisesrc=d=10:c=white:r=44100:a=0.3:seed=7")
        .args(args)
        .arg(&file)
        .status();
    assert!(made.expect("the tests need ffmpeg").success());
    file
}

/// The same noise through a lossy format and back into a lossless one.
pub fn fake_flac(folder: &Path) -> PathBuf {
    // White noise is harsher than music, so the encoder needs help with the cut.
    let cut = "firequalizer=gain='if(lt(f,15800),0,-120)':delay=0.05";
    let mp3 = noise(folder, "low.mp3", &["-af", cut, "-b:a", "128k"]);
    let file = folder.join("fake.flac");
    let made = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .args([&mp3, &file])
        .status();
    assert!(made.unwrap().success());
    file
}
