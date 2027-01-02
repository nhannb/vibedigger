//! Preview must work on an older, unchanged database, including stale links.
#![allow(clippy::unwrap_used)]

use std::cell::RefCell;
use std::fs;
use std::path::Path;
use std::process::Command;

use rusqlite::{Connection, params};
use serde_json::{Value, json};
use vibedigger::db::Db;
use vibedigger::library::{preview, tags::SongTags};

fn library() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vibedigger.db");
    drop(Db::open(&path).unwrap());
    let c = Connection::open(path).unwrap();
    c.execute_batch("PRAGMA user_version=18;
        INSERT INTO artist(id,name,name_key) VALUES(1,'Air','air');
        INSERT INTO album(id,artist_id,title,title_key,kind,release_date,source,source_id,edition_locked)
        VALUES(1,1,'Snow','snow','album','2021',NULL,NULL,1),
              (2,1,'Snow (Deluxe)','snow deluxe','album','2024','example','10',1),
              (3,1,'Snow (Deluxe Edition)','snow deluxe','album','2021',NULL,NULL,0);
        INSERT INTO track(id,album_id,artist_credit,title,disc,number,song_id,duration_ms,isrc)
        VALUES (1,1,'Air','Snow',1,1,1,144000,'one'),
               (2,2,'Air','Snow (feat. Guest)',1,1,1,144010,'two'),
               (3,3,'Air','Other',1,2,NULL,182000,'three');
        INSERT INTO file(id,path,track_id,duration_ms,size,added_at,mtime_ns)
        VALUES(1,'one.flac',1,144000,1,0,0),(2,'two.flac',3,182000,1,0,0);").unwrap();
    dir
}

#[test]
fn reports_guest_conflict_and_common_release_without_writing() {
    let dir = library();
    let path = dir.path().join("vibedigger.db");
    let before = fs::read(&path).unwrap();
    let mut result = vec![];
    preview::report(
        &path,
        dir.path(),
        true,
        |_, _| {
            Some(SongTags {
                release_mbid: Some("12345678-1234-1234-1234-123456789abc".into()),
                original_date: Some("2024".into()),
                ..Default::default()
            })
        },
        &mut result,
    )
    .unwrap();
    // The summary is a line of its own after the artist's.
    let text = String::from_utf8(result).unwrap();
    let artist: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(artist["covered_elsewhere_before"], 1);
    assert_eq!(artist["covered_elsewhere_after"], 0);
    assert_eq!(artist["changes"][0]["after"], "review");
    assert_eq!(artist["changes"][0]["in_completion"], false);
    let local = &artist["local"][0];
    assert_eq!(local["locked"], true);
    assert_eq!(local["candidates"][0]["lock_conflict"], true);
    assert_eq!(local["candidates"][0]["original_year_matches"], true);
    assert_eq!(local["candidates"][0]["conflicting_ids_at_position"], 1);
    assert_eq!(local["candidates"][1]["classification"], "same release ID");
    assert_eq!(before, fs::read(path).unwrap());
}

#[test]
fn cli_never_migrates_or_creates_a_database_and_reports_missing_tags() {
    let dir = library();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_vibedigger"))
            .arg("preview")
            .env("VIBEDIGGER_DATA_DIR", dir.path())
            .env("VIBEDIGGER_MUSIC_DIR", dir.path())
            .output()
            .unwrap()
    };
    let output = run();
    assert!(output.status.success(), "{:?}", output.stderr);
    let text = String::from_utf8(output.stdout).unwrap();
    let json: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(json["local"][0]["unreadable"], 1);
    assert_eq!(json["local"][0]["release_id"], Value::Null);
    let path = dir.path().join("vibedigger.db");
    let version: i64 = Connection::open(&path)
        .unwrap()
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 18);
    fs::rename(&path, dir.path().join("other.db")).unwrap();
    assert!(!run().status.success());
    assert!(!path.exists());
}

/// A made-up library on disk and in the database, for the summary line.
struct Shelf {
    dir: tempfile::TempDir,
    db: Connection,
}

impl Shelf {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("music")).unwrap();
        let path = dir.path().join("vibedigger.db");
        drop(Db::open(&path).unwrap());
        let db = Connection::open(path).unwrap();
        db.execute_batch(
            "INSERT INTO artist(id,name,name_key) VALUES
               (1,'The Paper Lanterns','the paper lanterns'),(2,'Marlow Quay','marlow quay');",
        )
        .unwrap();
        Self { dir, db }
    }

    fn album(&self, id: i64, artist: i64, title: &str, cover: Option<&str>) {
        self.db
            .execute(
                "INSERT INTO album(id,artist_id,title,title_key,kind,cover_url)
                 VALUES(?1,?2,?3,lower(?3),'album',?4)",
                params![id, artist, title, cover],
            )
            .unwrap();
    }

    fn track(&self, id: i64, album: i64, credit: &str, title: &str) {
        self.db
            .execute(
                "INSERT INTO track(id,album_id,artist_credit,title,number) VALUES(?1,?2,?3,?4,?1)",
                params![id, album, credit, title],
            )
            .unwrap();
    }

    fn id(&self, track: i64, column: &str, value: &str) {
        let sql = format!("UPDATE track SET {column}=?2 WHERE id=?1");
        self.db.execute(&sql, params![track, value]).unwrap();
    }

    /// A file in the database and on disk.
    fn file(&self, path: &str, track: Option<i64>, seconds: i64) {
        self.put(path);
        self.db
            .execute(
                "INSERT INTO file(path,track_id,duration_ms,size,mtime_ns,added_at)
                 VALUES(?1,?2,?3,1,0,0)",
                params![path, track, seconds * 1000],
            )
            .unwrap();
    }

    fn put(&self, path: &str) {
        let file = self.dir.path().join("music").join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, b"x").unwrap();
    }

    fn preview(&self) -> Vec<Value> {
        preview_lines(self.dir.path())
    }

    fn summary(&self) -> Value {
        self.preview().pop().unwrap()["summary"].clone()
    }
}

fn preview_lines(dir: &Path) -> Vec<Value> {
    let output = Command::new(env!("CARGO_BIN_EXE_vibedigger"))
        .arg("preview")
        .env("VIBEDIGGER_DATA_DIR", dir)
        .env("VIBEDIGGER_MUSIC_DIR", dir.join("music"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn the_summary_follows_the_artist_lines() {
    let lines = Shelf::new().preview();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["artist"], "The Paper Lanterns");
    assert_eq!(lines[1]["artist"], "Marlow Quay");
    let summary = &lines[2]["summary"];
    for name in [
        "audio_files",
        "album_folders",
        "missing_files",
        "songs_owned_twice",
        "songs_under_two_album_artists",
        "numbered_file_names",
        "albums_in_several_folders",
        "picture_only_folders",
        "albums_without_cover",
        "unreadable_files",
        "folders_with_different_tags",
        "release_ids_in_several_folders",
    ] {
        assert_eq!(summary[name]["count"], 0, "{name}");
    }
}

#[test]
fn an_album_with_a_song_in_a_second_folder_is_listed() {
    let shelf = Shelf::new();
    shelf.album(1, 1, "Harbour Lights", Some("https://covers.invalid/1"));
    for (id, title) in [(1, "Tide"), (2, "Quay"), (3, "Buoy")] {
        shelf.track(id, 1, "The Paper Lanterns", title);
    }
    shelf.file("Paper/Harbour Lights/01 Tide.flac", Some(1), 200);
    shelf.file("Paper/Harbour Lights/02 Quay.flac", Some(2), 201);
    shelf.file("Paper/Singles/03 Buoy.flac", Some(3), 202);
    let summary = shelf.summary();
    assert_eq!(
        summary["albums_in_several_folders"],
        json!({"count": 1, "albums": [{
            "album_id": 1, "album": "Harbour Lights", "artist": "The Paper Lanterns",
            "folders": ["Paper/Harbour Lights", "Paper/Singles"]
        }]})
    );
}

#[test]
fn counts_files_folders_and_what_is_wrong_with_them() {
    let shelf = Shelf::new();
    shelf.album(1, 1, "Harbour Lights", Some("https://covers.invalid/1"));
    shelf.album(2, 2, "Salt Road", None);
    shelf.album(3, 2, "Wished For", None);
    shelf.track(1, 1, "The Paper Lanterns", "Tide");
    shelf.track(2, 1, "The Paper Lanterns", "Quay");
    shelf.track(3, 2, "Marlow Quay", "Gull");
    shelf.track(4, 3, "Marlow Quay", "Absent");
    // The two discs are one folder and do not split the album.
    shelf.file("Paper/Harbour Lights/CD1/01 Tide.flac", Some(1), 200);
    shelf.file("Paper/Harbour Lights/Disc 2/01 Quay (2).flac", Some(2), 210);
    shelf.file("Marlow/Salt Road/01 Gull.mp3", Some(3), 220);
    // Not matched to a track, but a file all the same.
    shelf.file("loose.mp3", None, 100);
    shelf.file("Marlow/Gone/01 Lost (3).mp3", Some(4), 100);
    shelf
        .db
        .execute("UPDATE file SET missing_since=1 WHERE track_id=4", [])
        .unwrap();
    fs::remove_file(shelf.dir.path().join("music/Marlow/Gone/01 Lost (3).mp3")).unwrap();
    // A cover beside the discs belongs to an album folder.
    shelf.put("Paper/Harbour Lights/cover.jpg");
    shelf.put("Paper/artist.jpg");
    shelf.put("Marlow/Left Behind/cover.JPG");
    shelf.put("Marlow/Salt Road/Scans/back.png");
    // What a scan skips does not count either.
    shelf.put("Marlow/.hidden/cover.jpg");
    shelf.put("Marlow/@eaDir/thumb.jpg");
    let summary = shelf.summary();
    assert_eq!(
        summary["audio_files"],
        json!({"count": 4, "files": [
            "Marlow/Salt Road/01 Gull.mp3",
            "Paper/Harbour Lights/CD1/01 Tide.flac",
            "Paper/Harbour Lights/Disc 2/01 Quay (2).flac",
            "loose.mp3"
        ]})
    );
    assert_eq!(
        summary["album_folders"],
        json!({"count": 3, "folders": ["", "Marlow/Salt Road", "Paper/Harbour Lights"]})
    );
    assert_eq!(
        summary["missing_files"],
        json!({"count": 1, "files": ["Marlow/Gone/01 Lost (3).mp3"]})
    );
    assert_eq!(
        summary["numbered_file_names"],
        json!({"count": 1, "files": ["Paper/Harbour Lights/Disc 2/01 Quay (2).flac"]})
    );
    assert_eq!(summary["albums_in_several_folders"]["count"], 0);
    assert_eq!(
        summary["picture_only_folders"],
        json!({"count": 2, "folders": ["Marlow/Left Behind", "Marlow/Salt Road/Scans"]})
    );
    assert_eq!(
        summary["albums_without_cover"],
        json!({"count": 1, "albums": [
            {"album_id": 2, "album": "Salt Road", "artist": "Marlow Quay"}
        ]})
    );
}

/// The paths of each listed song.
fn songs(entry: &Value) -> Vec<Vec<&str>> {
    let songs = entry["songs"].as_array().unwrap();
    assert_eq!(entry["count"], songs.len());
    songs
        .iter()
        .map(|song| {
            let files = song["files"].as_array().unwrap();
            files.iter().map(|f| f["path"].as_str().unwrap()).collect()
        })
        .collect()
}

#[test]
fn a_song_on_two_albums_is_owned_twice() {
    let shelf = Shelf::new();
    for (id, artist) in [(1, 1), (2, 1), (3, 2)] {
        shelf.album(id, artist, &format!("Album {id}"), None);
    }
    // One ISRC, lengths 3 s apart, whatever the titles say.
    shelf.track(1, 1, "The Paper Lanterns", "Tide");
    shelf.track(2, 2, "The Paper Lanterns", "Tide (radio)");
    shelf.id(1, "isrc", "ZZAAA0000001");
    shelf.id(2, "isrc", "zzaaa0000001");
    shelf.file("1/tide.flac", Some(1), 200);
    shelf.file("2/tide.flac", Some(2), 203);
    // One recording ID.
    shelf.track(3, 1, "The Paper Lanterns", "Buoy");
    shelf.track(4, 2, "The Paper Lanterns", "Marker");
    shelf.id(3, "recording_mbid", "11111111-2222-3333-4444-555555555555");
    shelf.id(4, "recording_mbid", "11111111-2222-3333-4444-555555555555");
    shelf.file("1/buoy.flac", Some(3), 180);
    shelf.file("2/buoy.flac", Some(4), 180);
    // Title, main artist and length, under a second album artist.
    shelf.track(5, 1, "The Paper Lanterns", "Gull");
    shelf.track(
        6,
        3,
        "The Paper Lanterns feat. Marlow Quay",
        "Gull (Remastered)",
    );
    shelf.file("1/gull.flac", Some(5), 150);
    shelf.file("3/gull.flac", Some(6), 152);
    // Another length, another artist, and two copies on one album.
    shelf.track(7, 1, "The Paper Lanterns", "Pier");
    shelf.track(8, 2, "The Paper Lanterns", "Pier");
    shelf.file("1/pier.flac", Some(7), 100);
    shelf.file("2/pier.flac", Some(8), 104);
    shelf.track(9, 1, "The Paper Lanterns", "Anchor");
    shelf.track(10, 3, "Marlow Quay", "Anchor");
    shelf.file("1/anchor.flac", Some(9), 120);
    shelf.file("3/anchor.flac", Some(10), 120);
    shelf.track(11, 1, "The Paper Lanterns", "Rope");
    shelf.file("1/rope.flac", Some(11), 90);
    shelf.file("1/rope copy.flac", Some(11), 90);
    let summary = shelf.summary();
    let mut twice = songs(&summary["songs_owned_twice"]);
    twice.sort();
    assert_eq!(
        twice,
        [
            ["1/buoy.flac", "2/buoy.flac"],
            ["1/gull.flac", "3/gull.flac"],
            ["1/tide.flac", "2/tide.flac"]
        ]
    );
    assert_eq!(
        songs(&summary["songs_under_two_album_artists"]),
        [["1/gull.flac", "3/gull.flac"]]
    );
    let gull = &summary["songs_under_two_album_artists"]["songs"][0];
    assert_eq!(gull["title"], "Gull");
    assert_eq!(gull["files"][1]["album"], "Album 3");
    assert_eq!(gull["files"][1]["album_artist"], "Marlow Quay");
}

#[test]
fn a_shared_isrc_with_different_lengths_is_not_one_song() {
    let shelf = Shelf::new();
    shelf.album(1, 1, "Harbour Lights", None);
    shelf.album(2, 1, "Salt Road", None);
    shelf.track(1, 1, "The Paper Lanterns", "Tide");
    shelf.track(2, 2, "The Paper Lanterns", "Ebb");
    shelf.id(1, "isrc", "ZZAAA0000002");
    shelf.id(2, "isrc", "ZZAAA0000002");
    shelf.file("1/tide.flac", Some(1), 266);
    shelf.file("2/ebb.flac", Some(2), 144);
    assert_eq!(shelf.summary()["songs_owned_twice"]["count"], 0);
}

/// The scan stores 0 for a file whose header gives no length.
#[test]
fn files_of_unknown_length_are_not_one_song() {
    let shelf = Shelf::new();
    shelf.album(1, 1, "Harbour Lights", None);
    shelf.album(2, 1, "Salt Road", None);
    for (id, album) in [(1, 1), (2, 2), (3, 1), (4, 2)] {
        let title = if id < 3 { "Intro" } else { "Outro" };
        shelf.track(id, album, "The Paper Lanterns", title);
    }
    shelf.id(3, "isrc", "ZZAAA0000003");
    shelf.id(4, "isrc", "ZZAAA0000003");
    shelf.file("1/intro.flac", Some(1), 0);
    shelf.file("2/intro.flac", Some(2), 0);
    shelf.file("1/outro.flac", Some(3), 0);
    shelf.file("2/outro.flac", Some(4), 0);
    // A length of 0 on the track says no more than one on the file.
    shelf
        .db
        .execute("UPDATE track SET duration_ms=0", [])
        .unwrap();
    assert_eq!(shelf.summary()["songs_owned_twice"]["count"], 0);
}

#[test]
fn an_isrc_is_the_same_with_and_without_hyphens() {
    let shelf = Shelf::new();
    shelf.album(1, 1, "Harbour Lights", None);
    shelf.album(2, 1, "Salt Road", None);
    shelf.track(1, 1, "The Paper Lanterns", "Tide");
    shelf.track(2, 2, "The Paper Lanterns", "Ebb");
    shelf.id(1, "isrc", "ZZ-AAA-00-00004");
    shelf.id(2, "isrc", "ZZAAA0000004");
    shelf.file("1/tide.flac", Some(1), 200);
    shelf.file("2/ebb.flac", Some(2), 200);
    assert_eq!(
        songs(&shelf.summary()["songs_owned_twice"]),
        [["1/tide.flac", "2/ebb.flac"]]
    );
}

// Only Linux lets a test make such a name.
#[cfg(target_os = "linux")]
#[test]
fn a_name_that_is_not_text_may_be_audio() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let shelf = Shelf::new();
    shelf.put("Marlow/Salt Road/cover.jpg");
    shelf.put("Marlow/Tides/cover.jpg");
    shelf.put("Marlow/Notes/cover.jpg");
    let music = shelf.dir.path().join("music/Marlow");
    let name = OsStr::from_bytes(b"01 \xff.flac");
    fs::write(music.join("Salt Road").join(name), b"x").unwrap();
    // A folder that cannot be named may hold audio as well.
    fs::create_dir(music.join("Tides").join(OsStr::from_bytes(b"\xff"))).unwrap();
    fs::write(
        music.join("Notes").join(OsStr::from_bytes(b"\xff.txt")),
        b"x",
    )
    .unwrap();
    assert_eq!(
        shelf.summary()["picture_only_folders"],
        json!({"count": 1, "folders": ["Marlow/Notes"]})
    );
}

#[test]
fn a_folder_with_a_song_that_cannot_be_read_is_not_picture_only() {
    let shelf = Shelf::new();
    shelf.put("Marlow/Salt Road/cover.jpg");
    shelf.put("Marlow/Notes/cover.jpg");
    // A link to a drive that is not there, for example.
    let link = shelf.dir.path().join("music/Marlow/Salt Road/a.flac");
    std::os::unix::fs::symlink(shelf.dir.path().join("gone.flac"), link).unwrap();
    assert_eq!(
        shelf.summary()["picture_only_folders"],
        json!({"count": 1, "folders": ["Marlow/Notes"]})
    );
}

const FIRST_ID: &str = "11111111-2222-3333-4444-aaaaaaaaaaaa";
const SECOND_ID: &str = "99999999-2222-3333-4444-bbbbbbbbbbbb";

fn tagged(album: &str, album_artist: &str, date: &str, release: Option<&str>) -> SongTags {
    SongTags {
        album: Some(album.into()),
        album_artist: Some(album_artist.into()),
        date: Some(date.into()),
        release_mbid: release.map(Into::into),
        ..Default::default()
    }
}

/// The summary when the files hold these tags. Any other file cannot be read.
fn summary_of(files: &[(&str, SongTags)]) -> Value {
    let shelf = Shelf::new();
    for (path, _) in files {
        shelf.file(path, None, 200);
    }
    summary_with(&shelf, files)
}

fn summary_with(shelf: &Shelf, files: &[(&str, SongTags)]) -> Value {
    let mut out = vec![];
    preview::report(
        &shelf.dir.path().join("vibedigger.db"),
        &shelf.dir.path().join("music"),
        true,
        |_, path| {
            let found = files.iter().find(|(name, _)| *name == path);
            found.map(|(_, tags)| tags.clone())
        },
        &mut out,
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    let line: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    line["summary"].clone()
}

#[test]
fn a_folder_where_one_file_has_no_release_id_is_listed() {
    let with = tagged(
        "Harbour Lights",
        "The Paper Lanterns",
        "2001",
        Some(FIRST_ID),
    );
    let without = tagged("Harbour Lights", "The Paper Lanterns", "2001", None);
    let summary = summary_of(&[
        ("Paper/Harbour Lights/01.flac", with.clone()),
        ("Paper/Harbour Lights/02.flac", with),
        ("Paper/Harbour Lights/03.flac", without),
    ]);
    assert_eq!(
        summary["folders_with_different_tags"],
        json!({"count": 1, "folders": [{
            "folder": "Paper/Harbour Lights",
            "tags": [{"tag": "release_id", "values": [
                {"value": null, "files": 1},
                {"value": FIRST_ID, "files": 2}
            ]}]
        }]})
    );
}

#[test]
fn a_folder_lists_each_tag_that_its_files_disagree_in() {
    let first = tagged("Salt Road", "Marlow Quay", "1999-03-01", Some(FIRST_ID));
    let mut other = tagged("Salt Road (Deluxe)", "Marlow Quay & Friends", "2004", None);
    other.release_mbid = Some(FIRST_ID.to_uppercase());
    // Only the year of a date counts.
    let same_year = tagged("Salt Road", "Marlow Quay", "1999", Some(FIRST_ID));
    let summary = summary_of(&[
        ("Marlow/Salt Road/CD1/01.flac", first.clone()),
        ("Marlow/Salt Road/CD2/01.flac", other),
        ("Marlow/Tides/01.flac", first),
        ("Marlow/Tides/02.flac", same_year),
    ]);
    let listed = &summary["folders_with_different_tags"];
    assert_eq!(listed["count"], 1);
    assert_eq!(
        listed["folders"][0],
        json!({"folder": "Marlow/Salt Road", "tags": [
            {"tag": "album", "values": [
                {"value": "Salt Road", "files": 1},
                {"value": "Salt Road (Deluxe)", "files": 1}
            ]},
            {"tag": "album_artist", "values": [
                {"value": "Marlow Quay", "files": 1},
                {"value": "Marlow Quay & Friends", "files": 1}
            ]},
            {"tag": "year", "values": [
                {"value": "1999", "files": 1},
                {"value": "2004", "files": 1}
            ]}
        ]})
    );
}

#[test]
fn a_release_id_in_two_folders_is_listed() {
    let one = tagged(
        "Harbour Lights",
        "The Paper Lanterns",
        "2001",
        Some(FIRST_ID),
    );
    let discs = tagged("Salt Road", "Marlow Quay", "1999", Some(SECOND_ID));
    let none = tagged("Loose", "Marlow Quay", "1999", None);
    let summary = summary_of(&[
        ("Paper/Harbour Lights/01.flac", one.clone()),
        ("Paper/Singles/01.flac", one),
        // Two discs are one folder.
        ("Marlow/Salt Road/CD1/01.flac", discs.clone()),
        ("Marlow/Salt Road/CD2/01.flac", discs),
        // No ID is not an ID that folders share.
        ("Marlow/A/01.flac", none.clone()),
        ("Marlow/B/01.flac", none),
    ]);
    assert_eq!(
        summary["release_ids_in_several_folders"],
        json!({"count": 1, "releases": [{
            "release_id": FIRST_ID,
            "folders": ["Paper/Harbour Lights", "Paper/Singles"]
        }]})
    );
}

#[test]
fn a_file_that_cannot_be_read_is_named_and_not_counted_as_without_tags() {
    let shelf = Shelf::new();
    for name in ["01", "02", "03"] {
        shelf.file(&format!("Paper/Harbour Lights/{name}.flac"), None, 200);
    }
    // A file known as missing is not read at all.
    shelf
        .db
        .execute(
            "UPDATE file SET missing_since=1 WHERE path LIKE '%03.flac'",
            [],
        )
        .unwrap();
    let tags = tagged("Harbour Lights", "The Paper Lanterns", "2001", None);
    let summary = summary_with(&shelf, &[("Paper/Harbour Lights/01.flac", tags)]);
    assert_eq!(
        summary["unreadable_files"],
        json!({"count": 1, "files": ["Paper/Harbour Lights/02.flac"]})
    );
    assert_eq!(summary["folders_with_different_tags"]["count"], 0);
}

#[test]
fn each_file_is_read_once() {
    let shelf = Shelf::new();
    // No provider lists this album, so its files are read for the artist's line too.
    shelf.album(1, 1, "Harbour Lights", None);
    shelf.track(1, 1, "The Paper Lanterns", "Tide");
    shelf.file("Paper/Harbour Lights/01.flac", Some(1), 200);
    shelf.file("Paper/Harbour Lights/02.flac", Some(1), 200);
    shelf.file("loose.flac", None, 200);
    let reads = RefCell::new(Vec::new());
    let mut out = vec![];
    preview::report(
        &shelf.dir.path().join("vibedigger.db"),
        &shelf.dir.path().join("music"),
        true,
        |_, path| {
            reads.borrow_mut().push(path.to_owned());
            path.ends_with("01.flac")
                .then(|| tagged("Harbour Lights", "The Paper Lanterns", "2001", None))
        },
        &mut out,
    )
    .unwrap();
    let mut reads = reads.into_inner();
    reads.sort();
    assert_eq!(
        reads,
        [
            "Paper/Harbour Lights/01.flac",
            "Paper/Harbour Lights/02.flac",
            "loose.flac"
        ]
    );
    // What was read for the artist's line is what the summary says.
    let text = String::from_utf8(out).unwrap();
    let artist: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(artist["local"][0]["unreadable"], 1);
    let summary: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(
        summary["summary"]["unreadable_files"]["files"],
        json!(["Paper/Harbour Lights/02.flac", "loose.flac"])
    );
}

#[test]
fn without_tags_the_entries_about_them_are_left_out() {
    let shelf = Shelf::new();
    shelf.file("loose.flac", None, 200);
    let output = Command::new(env!("CARGO_BIN_EXE_vibedigger"))
        .args(["preview", "--no-tags"])
        .env("VIBEDIGGER_DATA_DIR", shelf.dir.path())
        .env("VIBEDIGGER_MUSIC_DIR", shelf.dir.path().join("music"))
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let line: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    let summary = &line["summary"];
    assert_eq!(summary["audio_files"]["count"], 1);
    assert_eq!(summary["albums_without_cover"]["count"], 0);
    for name in [
        "unreadable_files",
        "folders_with_different_tags",
        "release_ids_in_several_folders",
    ] {
        assert!(summary.get(name).is_none(), "{name}");
    }
}

#[test]
fn without_tags_no_music_file_is_opened() {
    let shelf = Shelf::new();
    // No provider lists this album. After a plain scan that is every album.
    shelf.album(1, 1, "Harbour Lights", None);
    shelf.track(1, 1, "The Paper Lanterns", "Tide");
    shelf.file("Paper/Harbour Lights/01.flac", Some(1), 200);
    let mut out = vec![];
    preview::report(
        &shelf.dir.path().join("vibedigger.db"),
        &shelf.dir.path().join("music"),
        false,
        |_, path| panic!("opened {path}"),
        &mut out,
    )
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    let artist: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    // Left out, so that nothing reads as "no release ID" or "unreadable".
    assert!(artist.get("local").is_none(), "{artist}");
    assert_eq!(artist["artist"], "The Paper Lanterns");
    assert_eq!(artist["links_changed"], 0);
}

#[test]
fn an_unknown_option_is_refused_before_anything_is_read() {
    let shelf = Shelf::new();
    let output = Command::new(env!("CARGO_BIN_EXE_vibedigger"))
        .args(["preview", "--no-tag"])
        .env("VIBEDIGGER_DATA_DIR", shelf.dir.path())
        .env("VIBEDIGGER_MUSIC_DIR", shelf.dir.path().join("music"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(
        error.contains("unknown option for preview: --no-tag"),
        "{error}"
    );
}

#[test]
fn a_database_from_the_oldest_release_is_read_and_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir(dir.path().join("music")).unwrap();
    let path = dir.path().join("vibedigger.db");
    let c = Connection::open(&path).unwrap();
    // v0.2.0 had the first 15 layout changes.
    c.execute_batch("PRAGMA foreign_keys=OFF").unwrap();
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/db/migrations");
    let mut files: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    for file in &files[..15] {
        c.execute_batch(&fs::read_to_string(file).unwrap()).unwrap();
    }
    c.execute_batch(
        "PRAGMA user_version=15;
         INSERT INTO artist(id,name,name_key) VALUES(1,'Marlow Quay','marlow quay');",
    )
    .unwrap();
    drop(c);
    let before = fs::read(&path).unwrap();
    let lines = preview_lines(dir.path());
    assert_eq!(lines[1]["summary"]["audio_files"]["count"], 0);
    assert_eq!(before, fs::read(path).unwrap());
}
