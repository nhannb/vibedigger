//! The commands, run as a user runs them.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::process::{Command, Output};

fn run(command: &str, root: &std::path::Path) -> (bool, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(env!("CARGO_BIN_EXE_vibedigger"))
        .args(command.split(' '))
        .env("VIBEDIGGER_DATA_DIR", root.join("data"))
        .env("VIBEDIGGER_MUSIC_DIR", root.join("music"))
        .env("VIBEDIGGER_DOWNLOADS_DIR", root.join("downloads"))
        .output()
        .unwrap();
    let text = [stdout, stderr]
        .map(|part| String::from_utf8(part).unwrap())
        .concat();
    (status.success(), text)
}

#[test]
fn check_and_scan_report_what_they_find() {
    let root = tempfile::tempdir().unwrap();
    let (good, text) = run("scan", root.path());
    assert!(
        !good && text.contains("cannot open the music folder"),
        "{text}"
    );
    assert!(!run("check --offline", root.path()).0);

    fs::create_dir(root.path().join("music")).unwrap();
    fs::create_dir(root.path().join("downloads")).unwrap();
    fs::write(root.path().join("music/a.mp3"), "not music").unwrap();
    assert!(run("check --offline", root.path()).0);
    let (good, text) = run("scan", root.path());
    assert!(good && text.contains("\"unreadable\": 1"), "{text}");
    assert!(!run("dance", root.path()).0);
}

#[test]
fn verified_scan_records_an_unreadable_file_without_moving_it() {
    let root = tempfile::tempdir().unwrap();
    let music = root.path().join("music");
    fs::create_dir(&music).unwrap();
    let file = music.join("broken.mp3");
    fs::write(&file, "not music").unwrap();

    let (good, text) = run("scan --verify", root.path());
    assert!(good && text.contains("\"unreadable\": 1"), "{text}");
    let db = rusqlite::Connection::open(root.path().join("data/vibedigger.db")).unwrap();
    let state: String = db
        .query_row("SELECT verify_state FROM file", [], |row| row.get(0))
        .unwrap();
    assert_eq!(state, "failed");
    assert_eq!(fs::read_to_string(file).unwrap(), "not music");
}
