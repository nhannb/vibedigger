//! Scans of small made-up music folders.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use lofty::config::WriteOptions;
use lofty::tag::{ItemKey, Tag, TagExt, TagType};
use vibedigger::db::Db;
use vibedigger::library::scan::{Progress, Report, ScanError, scan};

struct Library {
    folder: tempfile::TempDir,
    db: Db,
}

type Tags<'a> = &'a [(ItemKey, &'a str)];
use ItemKey::{
    AlbumArtist, AlbumTitle, DiscNumber, MusicBrainzReleaseArtistId, RecordingDate, TrackArtist,
    TrackNumber, TrackTitle,
};

impl Library {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("music")).unwrap();
        let db = Db::open(&folder.path().join("test.db")).unwrap();
        Self { folder, db }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folder.path().join("music").join(path)
    }

    /// Writes a short silent song. Each length gives another file size.
    fn song(&self, path: &str, length: u32, tags: Tags<'_>) {
        let file = self.path(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let samples = 800 * length;
        let mut wav = Vec::new();
        wav.extend(b"RIFF");
        wav.extend((36 + samples).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend(8000_u32.to_le_bytes());
        wav.extend(8000_u32.to_le_bytes());
        wav.extend(b"\x01\0\x08\0data");
        wav.extend(samples.to_le_bytes());
        wav.resize(wav.len() + samples as usize, 128);
        fs::write(&file, wav).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        for (key, value) in tags {
            assert!(tag.insert_text(*key, (*value).to_owned()));
        }
        tag.save_to_path(&file, WriteOptions::default()).unwrap();
    }

    fn album(&self, folder: &str, songs: u32) {
        for n in 1..=songs {
            let (title, number) = (format!("Song {n}"), n.to_string());
            let tags = [
                (TrackTitle, title.as_str()),
                (TrackArtist, "Air"),
                (AlbumTitle, folder),
                (TrackNumber, number.as_str()),
            ];
            self.song(&format!("{folder}/{n:02}.wav"), n, &tags);
        }
    }

    async fn scan_with(&self, accept_missing: bool) -> Result<Report, ScanError> {
        let (db, music) = (self.db.clone(), self.path(""));
        tokio::task::spawn_blocking(move || scan(&db, &music, accept_missing, &Progress::default()))
            .await
            .unwrap()
    }

    async fn scan(&self) -> Report {
        self.scan_with(false).await.unwrap()
    }

    /// The whole index as text, to see whether anything changed.
    async fn index(&self) -> Vec<String> {
        self.rows(
            "SELECT concat_ws('|', f.path, ar.id, ar.name, al.id, al.title, t.id, t.disc, t.number,
                              t.title, f.format, f.duration_ms, f.missing_since IS NOT NULL)
             FROM file f LEFT JOIN track t ON t.id = f.track_id
             LEFT JOIN album al ON al.id = t.album_id LEFT JOIN artist ar ON ar.id = al.artist_id
             ORDER BY f.path",
        )
        .await
    }

    async fn rows(&self, sql: &'static str) -> Vec<String> {
        let query = move |c: &rusqlite::Connection| {
            c.prepare(sql)?.query_map([], |row| row.get(0))?.collect()
        };
        self.db.read(query).await.unwrap()
    }
}

fn unchanged(files: usize) -> Report {
    Report {
        files,
        ..Report::default()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_scan_changes_nothing() {
    let library = Library::new();
    library.album("Moon Safari", 3);
    fs::write(library.path("cover.jpg"), "not audio").unwrap();
    fs::write(library.path("._01.wav"), "hidden").unwrap();

    assert_eq!(
        library.scan().await,
        Report {
            added: 3,
            ..unchanged(3)
        }
    );
    let index = library.index().await;
    assert_eq!(
        index[0],
        "Moon Safari/01.wav|1|Air|1|Moon Safari|1|1|1|Song 1|wav|100|0"
    );
    assert_eq!(library.scan().await, unchanged(3));
    assert_eq!(library.index().await, index);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_file_keeps_its_track_and_its_check_result() {
    let library = Library::new();
    library.album("Moon Safari", 3);
    library.scan().await;
    let set = "UPDATE file SET verify_state = 'verified' WHERE path LIKE '%02.wav'";
    library.db.write(move |t| t.execute(set, [])).await.unwrap();

    fs::create_dir(library.path("Air")).unwrap();
    fs::rename(
        library.path("Moon Safari/02.wav"),
        library.path("Air/two.wav"),
    )
    .unwrap();
    assert_eq!(
        library.scan().await,
        Report {
            moved: 1,
            ..unchanged(3)
        }
    );
    let moved =
        "SELECT concat_ws('|', id, track_id, verify_state) FROM file WHERE path = 'Air/two.wav'";
    assert_eq!(library.rows(moved).await, ["2|2|verified"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_copied_file_with_a_new_time_is_led_back_to_its_track_by_its_tags() {
    let library = Library::new();
    library.album("Moon Safari", 3);
    library.scan().await;
    let (old, new) = (library.path("Moon Safari/02.wav"), library.path("two.wav"));
    fs::rename(&old, &new).unwrap();
    let hour_ago = SystemTime::now() - Duration::from_secs(3600);
    fs::File::options()
        .write(true)
        .open(&new)
        .unwrap()
        .set_modified(hour_ago)
        .unwrap();

    assert_eq!(
        library.scan().await,
        Report {
            added: 1,
            missing: 1,
            ..unchanged(3)
        }
    );
    let tracks = "SELECT CAST(track_id AS TEXT) FROM file WHERE path = 'two.wav'";
    assert_eq!(library.rows(tracks).await, ["2"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unmounted_folder_marks_nothing_as_missing() {
    let library = Library::new();
    library.album("Moon Safari", 3);
    library.scan().await;
    let index = library.index().await;

    // The folder is there but empty, as an unmounted mount point is.
    fs::rename(
        library.path("Moon Safari"),
        library.folder.path().join("away"),
    )
    .unwrap();
    for accept in [false, true] {
        assert!(matches!(
            library.scan_with(accept).await,
            Err(ScanError::Empty(3))
        ));
    }
    // The folder itself is gone.
    fs::remove_dir(library.path("")).unwrap();
    assert!(matches!(
        library.scan_with(false).await,
        Err(ScanError::Folder(..))
    ));
    assert_eq!(library.index().await, index);
}

#[tokio::test(flavor = "multi_thread")]
async fn losing_much_of_the_library_stops_until_the_user_agrees() {
    let library = Library::new();
    library.album("One", 30);
    library.album("Two", 10);
    library.scan().await;
    let index = library.index().await;

    let away = library.folder.path().join("away");
    fs::rename(library.path("Two"), &away).unwrap();
    library.album("New", 1);
    let stopped = library.scan_with(false).await;
    assert!(matches!(
        stopped,
        Err(ScanError::TooManyLost {
            lost: 10,
            known: 40
        })
    ));
    assert_eq!(library.index().await, index);

    let report = library.scan_with(true).await.unwrap();
    assert_eq!(
        report,
        Report {
            added: 1,
            missing: 10,
            ..unchanged(31)
        }
    );

    fs::rename(&away, library.path("Two")).unwrap();
    assert_eq!(
        library.scan().await,
        Report {
            returned: 10,
            ..unchanged(41)
        }
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_file_is_recorded_and_the_rest_carries_on() {
    let library = Library::new();
    library.album("Moon Safari", 2);
    fs::write(library.path("Moon Safari/00.flac"), "this is not music").unwrap();
    assert_eq!(
        library.scan().await,
        Report {
            added: 3,
            unreadable: 1,
            ..unchanged(3)
        }
    );
    let bad = "SELECT path FROM file WHERE read_error IS NOT NULL AND track_id IS NULL";
    assert_eq!(library.rows(bad).await, ["Moon Safari/00.flac"]);
    // It is not read again until it changes.
    assert_eq!(library.scan().await, unchanged(3));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retagged_file_moves_to_its_new_album_and_leaves_no_empty_one() {
    let library = Library::new();
    library.album("Mon Safari", 1);
    library.scan().await;
    let tags = [
        (TrackTitle, "Song 1"),
        (TrackArtist, "Air"),
        (AlbumTitle, "Moon Safari"),
    ];
    library.song("Mon Safari/01.wav", 9, &tags);
    assert_eq!(
        library.scan().await,
        Report {
            changed: 1,
            ..unchanged(1)
        }
    );
    assert_eq!(
        library.rows("SELECT title FROM album").await,
        ["Moon Safari"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn songs_are_filed_by_what_their_tags_mean() {
    let library = Library::new();
    const ONE: &str = "aaaaaaaa-0000-0000-0000-000000000001";
    const TWO: &str = "aaaaaaaa-0000-0000-0000-000000000002";
    let song = |path: &str, length, title, artist, more: Tags<'_>| {
        let mut tags = vec![(TrackTitle, title), (TrackArtist, artist)];
        tags.extend(more);
        library.song(path, length, &tags);
    };
    // Two qualities of one song are two files of one track.
    song(
        "a/1.wav",
        1,
        "Buddy Holly",
        "Weezer",
        &[(AlbumTitle, "Weezer"), (RecordingDate, "1994")],
    );
    song(
        "a/2.wav",
        2,
        "Buddy Holly",
        "WEEZER",
        &[(AlbumTitle, "Weezer"), (RecordingDate, "1994-05-10")],
    );
    // The same title years later is another album.
    song(
        "b/1.wav",
        3,
        "Island in the Sun",
        "Weezer",
        &[(AlbumTitle, "Weezer"), (RecordingDate, "2001")],
    );
    // Guests do not split an album, and neither do the songs' own years.
    let hits = [(AlbumTitle, "Hits"), (AlbumArtist, "Various Artists")];
    song(
        "c/1.wav",
        4,
        "Old",
        "A",
        &[hits[0], hits[1], (RecordingDate, "1971")],
    );
    song(
        "c/2.wav",
        5,
        "New",
        "B feat. C",
        &[hits[0], hits[1], (RecordingDate, "1999")],
    );
    // The same song title on another disc is another track.
    song(
        "d/1.wav",
        6,
        "Intro",
        "D",
        &[(AlbumTitle, "Double"), (DiscNumber, "1")],
    );
    song(
        "d/2.wav",
        7,
        "Intro",
        "D",
        &[(AlbumTitle, "Double"), (DiscNumber, "2")],
    );
    // Two artists can share a name.
    song(
        "e/1.wav",
        8,
        "X",
        "Nirvana",
        &[(AlbumTitle, "E"), (MusicBrainzReleaseArtistId, ONE)],
    );
    song(
        "f/1.wav",
        9,
        "Y",
        "Nirvana",
        &[(AlbumTitle, "F"), (MusicBrainzReleaseArtistId, TWO)],
    );
    // No album, and nothing to go by at all.
    song("g.wav", 10, "Loose", "G", &[]);
    library.song("h.wav", 11, &[(AlbumTitle, "Only an album")]);

    library.scan().await;
    let albums = "SELECT concat_ws('|', ar.name, al.title, al.kind, substr(al.release_date, 1, 4),
                         count(DISTINCT t.id), count(f.id))
                  FROM album al JOIN artist ar ON ar.id = al.artist_id JOIN track t ON t.album_id = al.id
                  JOIN file f ON f.track_id = t.id GROUP BY al.id ORDER BY min(f.path)";
    let expected = [
        "Weezer|Weezer|album|1994|1|2",
        "Weezer|Weezer|album|2001|1|1",
        "Various Artists|Hits|album|1971|2|2",
        "D|Double|album|2|2",
        "Nirvana|E|album|1|1",
        "Nirvana|F|album|1|1",
        "G|Loose|single|1|1",
    ];
    assert_eq!(library.rows(albums).await, expected);
    assert_eq!(
        library
            .rows("SELECT name FROM artist WHERE name = 'Nirvana'")
            .await
            .len(),
        2
    );
    let unfiled = "SELECT path FROM file WHERE track_id IS NULL";
    assert_eq!(library.rows(unfiled).await, ["h.wav"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_guest_is_credited_on_the_song_without_splitting_the_album() {
    let library = Library::new();
    library.song(
        "a/1.wav",
        1,
        &[
            (TrackTitle, "One"),
            (TrackArtist, "Air"),
            (AlbumTitle, "Together"),
        ],
    );
    library.song(
        "a/2.wav",
        2,
        &[
            (TrackTitle, "Two"),
            (TrackArtist, "Air feat. Beck"),
            (AlbumTitle, "Together"),
        ],
    );
    library.song(
        "b/1.wav",
        3,
        &[
            (TrackTitle, "Three"),
            (TrackArtist, "Air feat. Beck"),
            (AlbumArtist, "Various Artists"),
            (AlbumTitle, "Other"),
        ],
    );
    library.scan().await;
    assert_eq!(library.rows("SELECT artist.name || '|' || track.artist_credit FROM track JOIN album ON album.id = album_id JOIN artist ON artist.id = artist_id ORDER BY track.title").await,
        ["Air|Air","Various Artists|Air feat. Beck","Air|Air feat. Beck"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn guest_credits_survive_grouping_and_an_unchanged_rescan() {
    let library = Library::new();
    let credit = "Michael Bublé feat. Sharon Jones and the Dap‐Kings";
    library.song(
        "one.wav",
        1,
        &[
            (TrackTitle, "One"),
            (AlbumArtist, credit),
            (AlbumTitle, "One"),
        ],
    );
    library.song(
        "two.wav",
        2,
        &[
            (TrackTitle, "Two"),
            (TrackArtist, "Michael Bublé FT. Guest"),
        ],
    );
    library.song(
        "three.wav",
        3,
        &[
            (TrackTitle, "Three"),
            (TrackArtist, "Michael Bublé featuring Guest"),
            (AlbumArtist, credit),
            (AlbumTitle, "Three"),
        ],
    );
    let bytes = fs::read(library.path("one.wav")).unwrap();
    library.scan().await;
    let names = "SELECT name FROM artist";
    assert_eq!(library.rows(names).await, ["Michael Bublé"]);
    let tracks = "SELECT concat_ws('|',file.id,track.id,album_id,artist_credit) FROM file JOIN track ON track.id=file.track_id ORDER BY file.path";
    let before = library.rows(tracks).await;
    assert!(before[0].ends_with(credit));
    assert!(before[1].ends_with("Michael Bublé featuring Guest"));
    assert!(before[2].ends_with("Michael Bublé FT. Guest"));

    // Simulate the pre-fix index, without touching the files or their timestamps.
    library
        .db
        .write(move |tx| {
            tx.execute(
                "INSERT INTO artist(name,name_key,followed) VALUES (?1,'old',1)",
                [credit],
            )?;
            tx.execute(
                "UPDATE album SET artist_id=last_insert_rowid() WHERE title='One'",
                [],
            )?;
            tx.execute(
                "INSERT INTO artist_match VALUES (last_insert_rowid(),'example','123','user')",
                [],
            )?;
            Ok(())
        })
        .await
        .unwrap();
    for _ in 0..2 {
        assert_eq!(library.scan().await, unchanged(3));
        assert_eq!(library.rows(names).await, ["Michael Bublé"]);
        assert_eq!(library.rows("SELECT name FROM artist JOIN artist_match ON artist_id=artist.id WHERE followed AND basis='user' AND source_id='123'").await, ["Michael Bublé"]);
        assert_eq!(library.rows(tracks).await, before);
        assert_eq!(fs::read(library.path("one.wav")).unwrap(), bytes);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn group_names_and_distinct_artist_ids_stay_separate() {
    let library = Library::new();
    library.song(
        "a.wav",
        1,
        &[
            (TrackTitle, "One"),
            (TrackArtist, "Little Feat"),
            (AlbumTitle, "One"),
        ],
    );
    library.song(
        "b.wav",
        2,
        &[(TrackTitle, "Two"), (AlbumArtist, "Simon & Garfunkel")],
    );
    library.scan().await;
    library
        .db
        .write(|tx| {
            tx.execute_batch(
                "INSERT INTO artist (name,name_key,mbid,followed) VALUES
        ('Air','air','first',1), ('Air (feat. Beck)','old','second',1);",
            )
        })
        .await
        .unwrap();
    library.scan().await;
    assert_eq!(
        library.rows("SELECT name FROM artist ORDER BY name").await,
        ["Air", "Air", "Little Feat", "Simon & Garfunkel"]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn overlapping_catalogues_keep_the_owned_copy_on_either_side() {
    let library = Library::new();
    library.song("a.wav", 1, &[(TrackTitle, "One"), (TrackArtist, "Air")]);
    library.song(
        "b.wav",
        2,
        &[(TrackTitle, "Two"), (TrackArtist, "Air feat. Beck")],
    );
    library.scan().await;
    let before = library.index().await;
    library
        .db
        .write(|tx| {
            tx.execute_batch(
        "INSERT INTO artist (id,name,name_key) VALUES (99,'Air feat. Beck','air feat beck');
         UPDATE album SET artist_id=99 WHERE title='Two';
         UPDATE album SET source='example',source_id=title;
         INSERT INTO album (artist_id,title,title_key,kind,source,source_id)
         SELECT iif(artist_id=99,1,99),title,title_key,kind,source,source_id FROM album;"
    )
        })
        .await
        .unwrap();
    library.scan().await;
    assert_eq!(library.index().await, before);
    assert_eq!(
        library.rows("SELECT title FROM album ORDER BY title").await,
        ["One", "Two"]
    );
    assert_eq!(library.rows("SELECT name FROM artist").await, ["Air"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn overlapping_owned_releases_leave_both_artists_intact() {
    let library = Library::new();
    library.song("a.wav", 1, &[(TrackTitle, "One"), (TrackArtist, "Air")]);
    library.song(
        "b.wav",
        2,
        &[(TrackTitle, "Two"), (TrackArtist, "Air feat. Beck")],
    );
    library.scan().await;
    library
        .db
        .write(|tx| {
            tx.execute_batch(
        "INSERT INTO artist (id,name,name_key) VALUES (99,'Air feat. Beck','air feat beck');
         UPDATE album SET artist_id=99 WHERE title='Two';
         UPDATE album SET source='example',source_id='shared';"
    )
        })
        .await
        .unwrap();
    let before = library.index().await;
    library.scan().await;
    assert_eq!(library.index().await, before);
    assert_eq!(
        library.rows("SELECT name FROM artist ORDER BY name").await,
        ["Air", "Air feat. Beck"]
    );
}
