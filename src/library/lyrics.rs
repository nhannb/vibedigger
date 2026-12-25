//! The lyrics beside a song: a file with the song's name that ends in `.lrc`,
//! with times, or in `.txt`, without.
//!
//! They belong to the song, so they go where its audio file goes. No lyrics are
//! ever overwritten, and none are deleted while they are the only copy.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use rusqlite::Transaction;

use super::moves::{copy_checked, move_file, part_path};
use super::tags::is_audio;

const ENDINGS: [&str; 2] = ["lrc", "txt"];

/// The other files in the folder that have the name of this one, which may be
/// gone itself.
fn namesakes(audio: &Path) -> Vec<PathBuf> {
    let (Some(folder), Some(stem)) = (audio.parent(), audio.file_stem()) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let paths = entries.flatten().map(|entry| entry.path());
    let mut found: Vec<PathBuf> = paths
        .filter(|path| path.file_stem() == Some(stem) && path != audio && path.is_file())
        .collect();
    found.sort();
    found
}

fn ending(path: &Path) -> String {
    let ending = path.extension().unwrap_or_default();
    ending.to_string_lossy().to_lowercase()
}

/// The lyrics of an audio file, which may be gone itself.
pub fn beside(audio: &Path) -> Vec<PathBuf> {
    let mut found = namesakes(audio);
    found.retain(|path| ENDINGS.contains(&ending(path).as_str()));
    found
}

fn has_twin(audio: &Path) -> bool {
    let twins = namesakes(audio);
    twins.iter().any(|path| is_audio(&path.to_string_lossy()))
}

fn is_same(a: &Path, b: &Path) -> bool {
    let read = || Ok::<_, io::Error>(fs::read(a)? == fs::read(b)?);
    read().unwrap_or(false)
}

/// Brings the lyrics to where the audio file went. Those that another file
/// needs, or that `must_stay`, are copied.
///
/// What cannot go stays where it is: the song has moved all the same.
pub fn follow(from: &Path, to: &Path, must_stay: bool) {
    let must_stay = must_stay || has_twin(from);
    for lyrics in beside(from) {
        let target = to.with_extension(ending(&lyrics));
        let done = if target.symlink_metadata().is_ok() {
            if must_stay || target == lyrics || !is_same(&lyrics, &target) {
                continue;
            }
            fs::remove_file(&lyrics)
        } else if must_stay {
            copy(&lyrics, &target)
        } else {
            move_file(&lyrics, &target)
        };
        if let Err(error) = done {
            tracing::warn!(lyrics = %lyrics.display(), %error, "could not move the lyrics");
        }
    }
}

/// Gives a song's lyrics to the file that takes its place, unless that has
/// some.
pub fn hand_on(from: &Path, heir: &Path) {
    if beside(heir).is_empty() {
        follow(from, heir, true);
    }
}

/// Removes the lyrics of a file that is gone for good.
pub fn remove(audio: &Path) {
    for lyrics in beside(audio) {
        let _ = fs::remove_file(lyrics);
    }
}

/// Removes those that are also beside the other file.
pub fn remove_copied(audio: &Path, other: &Path) {
    if has_twin(audio) {
        return;
    }
    let kept = beside(other);
    for lyrics in beside(audio) {
        if kept.iter().any(|other| is_same(&lyrics, other)) {
            let _ = fs::remove_file(lyrics);
        }
    }
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let part = part_path(to).ok_or_else(|| io::Error::other("the name is not valid text"))?;
    let copied = copy_checked(from, &part).and_then(|()| settle(&part, to));
    let _ = fs::remove_file(&part);
    copied
}

/// Gives a complete file its name, if that is free.
fn settle(part: &Path, to: &Path) -> io::Result<()> {
    // Unlike a rename, a link fails if the name is taken. Not every volume has
    // links.
    match fs::hard_link(part, to) {
        Err(error) if error.kind() != io::ErrorKind::AlreadyExists => {
            if to.symlink_metadata().is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(part, to)
        }
        done => done,
    }
}

/// Writes new lyrics beside an audio file.
pub fn write(audio: &Path, text: &str, is_timed: bool) -> io::Result<()> {
    let to = audio.with_extension(if is_timed { "lrc" } else { "txt" });
    let part = part_path(&to).ok_or_else(|| io::Error::other("the name is not valid text"))?;
    let write = || {
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&part)?;
        file.write_all(text.trim_end().as_bytes())?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        settle(&part, &to)
    };
    let written = write();
    let _ = fs::remove_file(&part);
    written
}

/// Puts a song on the list, unless it is there.
pub fn want(tx: &Transaction<'_>, track: i64) -> rusqlite::Result<()> {
    tx.prepare_cached(
        "INSERT INTO lyrics (track_id, state) SELECT id, 'wanted' FROM track WHERE id = ?1
         ON CONFLICT (track_id) DO UPDATE SET state = 'wanted', checked_at = NULL, tries = 0
             WHERE state != 'wanted'",
    )?
    .execute([track])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lyrics_are_never_overwritten() {
        let root = tempfile::tempdir().unwrap();
        let at = |name: &str| root.path().join(name);
        fs::write(at("a. b.lrc"), "mine").unwrap();
        assert!(write(&at("a. b.flac"), "[00:01.00] theirs", true).is_err());
        write(&at("c.flac"), "[00:01.00] theirs\n\n", true).unwrap();
        assert_eq!(
            fs::read_to_string(at("c.lrc")).unwrap(),
            "[00:01.00] theirs\n"
        );
        // Neither has room for the other, so both stay.
        follow(&at("a. b.flac"), &at("c.flac"), false);
        hand_on(&at("a. b.flac"), &at("c.flac"));
        assert_eq!(fs::read_to_string(at("a. b.lrc")).unwrap(), "mine");
        assert_eq!(
            fs::read_to_string(at("c.lrc")).unwrap(),
            "[00:01.00] theirs\n"
        );
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 2);
    }

    #[test]
    fn lyrics_that_another_file_uses_are_copied() {
        let root = tempfile::tempdir().unwrap();
        let at = |name: &str| root.path().join(name);
        for name in ["a.mp3", "a.LRC", "a.jpg", "ab.txt"] {
            fs::write(at(name), name).unwrap();
        }
        follow(&at("a.flac"), &at("b.flac"), false);
        assert!(at("a.LRC").is_file() && at("b.lrc").is_file());
        fs::remove_file(at("a.mp3")).unwrap();
        follow(&at("a.flac"), &at("c.flac"), false);
        assert!(!at("a.LRC").exists() && at("c.lrc").is_file());
        assert!(at("a.jpg").is_file() && at("ab.txt").is_file());
    }
}
