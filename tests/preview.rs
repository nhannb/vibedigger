//! Preview must work on an older, unchanged database, including stale links.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::process::Command;

use rusqlite::Connection;
use serde_json::Value;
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
    let artist: Value = serde_json::from_slice(&result).unwrap();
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
    let json: Value = serde_json::from_slice(&output.stdout).unwrap();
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
