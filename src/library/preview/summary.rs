//! The last line of the report: counts that show whether albums and songs are
//! consistent. Lists can be long, so they are written as they are read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

use rusqlite::{Transaction, params};
use serde_json::{Value, json};

use crate::library::tags::{SongTags, is_audio};
use crate::rules::discography::name_key;
use crate::rules::matching::disc_folder;
use crate::rules::songs::{song_key, without_guests};

pub(super) mod folder_tags;

/// Two files whose lengths differ by more are not the same recording.
const SAME_LENGTH_MS: i64 = 3000;
const PRESENT: &str = "SELECT path FROM main.file WHERE missing_since IS NULL ORDER BY path";
const PICTURE_ENDINGS: &[&str] = &["bmp", "gif", "jpeg", "jpg", "png", "tif", "tiff", "webp"];

pub fn write(
    tx: &Transaction<'_>,
    music: &Path,
    tags: Option<&impl Fn(i64, &str) -> Option<SongTags>>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    tx.execute_batch(
        "CREATE TEMP TABLE folder (name TEXT PRIMARY KEY) WITHOUT ROWID;
         CREATE TEMP TABLE same (key TEXT NOT NULL, ms INTEGER NOT NULL, file INTEGER NOT NULL);",
    )?;
    write!(out, "{{\"summary\":{{\"audio_files\":")?;
    let mut list = List::open(out, "files")?;
    let mut files = tx.prepare(PRESENT)?;
    let mut keep = tx.prepare("INSERT OR IGNORE INTO temp.folder VALUES (?1)")?;
    let mut rows = files.query([])?;
    while let Some(row) = rows.next()? {
        let path = row.get_ref(0)?.as_str()?;
        keep.execute([album_folder(path)])?;
        list.push(&json!(path))?;
    }
    list.close()?;

    write!(out, ",\"album_folders\":")?;
    let mut list = List::open(out, "folders")?;
    let mut folders = tx.prepare("SELECT name FROM temp.folder ORDER BY name")?;
    let mut rows = folders.query([])?;
    while let Some(row) = rows.next()? {
        list.push(&json!(row.get_ref(0)?.as_str()?))?;
    }
    list.close()?;

    write!(out, ",\"missing_files\":")?;
    let mut list = List::open(out, "files")?;
    let mut missing =
        tx.prepare("SELECT path FROM main.file WHERE missing_since IS NOT NULL ORDER BY path")?;
    let mut rows = missing.query([])?;
    while let Some(row) = rows.next()? {
        list.push(&json!(row.get_ref(0)?.as_str()?))?;
    }
    list.close()?;

    owned_twice(tx, out)?;

    write!(out, ",\"numbered_file_names\":")?;
    let mut list = List::open(out, "files")?;
    let mut present = tx.prepare(PRESENT)?;
    let mut rows = present.query([])?;
    while let Some(row) = rows.next()? {
        let path = row.get_ref(0)?.as_str()?;
        if is_numbered(path) {
            list.push(&json!(path))?;
        }
    }
    list.close()?;

    split_albums(tx, out)?;

    write!(out, ",\"picture_only_folders\":")?;
    let mut list = List::open(out, "folders")?;
    look_for_pictures(music, "", &mut list)?;
    list.close()?;

    write!(out, ",\"albums_without_cover\":")?;
    let mut list = List::open(out, "albums")?;
    let mut albums = tx.prepare(
        "SELECT a.id, a.title, artist.name FROM main.album a
         JOIN main.artist ON artist.id = a.artist_id
         WHERE coalesce(a.cover_url, '') = '' AND EXISTS (SELECT 1 FROM main.track t
             JOIN main.file f ON f.track_id = t.id
             WHERE t.album_id = a.id AND f.missing_since IS NULL)
         ORDER BY a.id",
    )?;
    let mut rows = albums.query([])?;
    while let Some(row) = rows.next()? {
        list.push(&json!({
            "album_id": row.get::<_, i64>(0)?,
            "album": row.get_ref(1)?.as_str()?,
            "artist": row.get_ref(2)?.as_str()?,
        }))?;
    }
    list.close()?;

    if let Some(tags) = tags {
        folder_tags::write(tx, tags, out)?;
    }
    writeln!(out, "}}}}")?;
    Ok(())
}

/// `{"<name>":[...],"count":n}`, written one item at a time.
struct List<'a, W: Write> {
    out: &'a mut W,
    count: usize,
}

impl<'a, W: Write> List<'a, W> {
    fn open(out: &'a mut W, name: &str) -> io::Result<Self> {
        write!(out, "{{\"{name}\":[")?;
        Ok(Self { out, count: 0 })
    }

    fn push(&mut self, item: &Value) -> io::Result<()> {
        write!(self.item()?, "{item}")
    }

    /// Where to write the next item, for one that is written in parts.
    fn item(&mut self) -> io::Result<&mut W> {
        if self.count > 0 {
            write!(self.out, ",")?;
        }
        self.count += 1;
        Ok(self.out)
    }

    fn close(self) -> io::Result<()> {
        write!(self.out, "],\"count\":{}}}", self.count)
    }
}

/// The folder of a file, where the discs of an album are one folder.
fn album_folder(path: &str) -> &str {
    let folder = path.rsplit_once('/').map_or("", |(folder, _)| folder);
    let (parent, name) = folder.rsplit_once('/').unwrap_or(("", folder));
    if disc_folder(name).is_some() {
        parent
    } else {
        folder
    }
}

/// "Song (2).flac" is what a second copy of "Song.flac" is often called.
fn is_numbered(path: &str) -> bool {
    let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem.strip_suffix(')')
        .and_then(|stem| stem.rsplit_once(" ("))
        .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Writes the folders under `folder` that hold pictures and no audio, not even
/// further down. Says whether there is audio in it. Skips what a scan skips.
fn look_for_pictures(
    music: &Path,
    folder: &str,
    list: &mut List<'_, impl Write>,
) -> io::Result<bool> {
    let entries = match fs::read_dir(music.join(folder)) {
        Ok(entries) => entries,
        Err(error) if folder.is_empty() => return Err(error),
        Err(error) => {
            eprintln!("cannot open folder {folder:?}: {error}");
            // It may hold audio, so the folders above it are not listed.
            return Ok(true);
        }
    };
    let (mut audio, mut pictures) = (false, false);
    let mut inside = BTreeSet::new();
    for entry in entries {
        // As in a scan, one bad entry costs a warning and not the report.
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                eprintln!("cannot read the whole folder {folder:?}: {error}");
                // The rest may hold audio.
                audio = true;
                break;
            }
        };
        let name = entry.file_name();
        if name.as_encoded_bytes().starts_with(b".") || name == "@eaDir" {
            continue;
        }
        let kind = match entry.file_type() {
            Ok(kind) => kind,
            // It went away while the folder was read.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                eprintln!("cannot look at {:?}: {error}", entry.path());
                audio = true;
                continue;
            }
        };
        let Some(text) = name.to_str() else {
            // A scan leaves it out, but it may hold audio.
            audio |= kind.is_dir() || is_audio(&name.to_string_lossy());
            continue;
        };
        // A linked folder could lead back here.
        if kind.is_dir() {
            inside.insert(text.to_owned());
        } else {
            match fs::metadata(entry.path()) {
                Ok(details) if details.is_file() => {
                    audio |= is_audio(text);
                    pictures |= text.rsplit_once('.').is_some_and(|(_, ending)| {
                        PICTURE_ENDINGS.contains(&ending.to_ascii_lowercase().as_str())
                    });
                }
                Ok(_) => {}
                // It went away while the folder was read. A link that leads
                // nowhere is still there, and may lead to audio.
                Err(error) if error.kind() == io::ErrorKind::NotFound && !kind.is_symlink() => {}
                Err(error) => {
                    eprintln!("cannot look at {:?}: {error}", entry.path());
                    audio = true;
                }
            }
        }
    }
    for name in inside {
        let path = if folder.is_empty() {
            name
        } else {
            format!("{folder}/{name}")
        };
        audio |= look_for_pictures(music, &path, list)?;
    }
    if pictures && !audio {
        list.push(&json!(folder))?;
    }
    Ok(audio)
}

/// Albums whose files are in two or more album folders.
fn split_albums(tx: &Transaction<'_>, out: &mut impl Write) -> anyhow::Result<()> {
    write!(out, ",\"albums_in_several_folders\":")?;
    let mut list = List::open(out, "albums")?;
    let mut stmt = tx.prepare(
        "SELECT a.id, a.title, artist.name, f.path FROM main.album a
         JOIN main.artist ON artist.id = a.artist_id
         JOIN main.track t ON t.album_id = a.id
         JOIN main.file f ON f.track_id = t.id
         WHERE f.missing_since IS NULL ORDER BY a.id",
    )?;
    let mut rows = stmt.query([])?;
    let mut album: Option<(i64, String, String)> = None;
    let mut folders = BTreeSet::new();
    loop {
        let row = rows.next()?;
        let id: Option<i64> = row.map(|row| row.get(0)).transpose()?;
        if id != album.as_ref().map(|album| album.0) {
            if let Some((id, title, artist)) = &album
                && folders.len() > 1
            {
                list.push(&json!({
                    "album_id": id, "album": title, "artist": artist, "folders": folders
                }))?;
            }
            folders.clear();
            album = match row {
                Some(row) => Some((row.get(0)?, row.get(1)?, row.get(2)?)),
                None => None,
            };
        }
        let Some(row) = row else { break };
        folders.insert(album_folder(row.get_ref(3)?.as_str()?).to_owned());
    }
    list.close()?;
    Ok(())
}

/// Which files are linked to which, so that each song is found once.
#[derive(Default)]
struct Groups(HashMap<i64, i64>);

impl Groups {
    fn root(&mut self, file: i64) -> i64 {
        let mut root = file;
        while let Some(&up) = self.0.get(&root)
            && up != root
        {
            root = up;
        }
        self.0.insert(file, root);
        root
    }

    fn join(&mut self, one: i64, other: i64) {
        let (one, other) = (self.root(one), self.root(other));
        self.0.insert(one.max(other), one.min(other));
    }
}

struct Copy {
    title: String,
    credit: String,
    path: String,
    album_id: i64,
    album: String,
    artist_id: i64,
    album_artist: String,
}

/// Songs that have files on two or more albums. Two files are one song if their
/// lengths agree and they share an ISRC, a recording ID, or the title and main
/// artist.
fn owned_twice(tx: &Transaction<'_>, out: &mut impl Write) -> anyhow::Result<()> {
    let mut insert = tx.prepare("INSERT INTO temp.same VALUES (?1, ?2, ?3)")?;
    let mut stmt = tx.prepare(
        // 0 is what the scan stores when a file's header gives no length.
        "SELECT f.id, coalesce(nullif(f.duration_ms, 0), nullif(t.duration_ms, 0)),
             t.isrc, t.recording_mbid,
             t.title, t.artist_credit
         FROM main.file f JOIN main.track t ON t.id = f.track_id
         WHERE f.missing_since IS NULL",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let file: i64 = row.get(0)?;
        let Some(ms) = row.get::<_, Option<i64>>(1)? else {
            continue;
        };
        // Written with hyphens by some taggers and without by others.
        let isrc = row
            .get::<_, Option<String>>(2)?
            .map(|id| id.replace('-', ""));
        let recording: Option<String> = row.get(3)?;
        let title = song_key(row.get_ref(4)?.as_str()?);
        let artist = name_key(&without_guests(row.get_ref(5)?.as_str()?));
        let ids = [("isrc", isrc), ("recording", recording)];
        for (kind, id) in ids {
            if let Some(id) = id.filter(|id| !id.is_empty()) {
                let key = format!("{kind}\n{}", id.to_ascii_lowercase());
                insert.execute(params![key, ms, file])?;
            }
        }
        insert.execute(params![format!("name\n{artist}\n{title}"), ms, file])?;
    }

    // Lengths in order: each file is linked to the one before it if they agree.
    let mut groups = Groups::default();
    let mut stmt = tx.prepare("SELECT key, ms, file FROM temp.same ORDER BY key, ms, file")?;
    let mut rows = stmt.query([])?;
    let mut last: Option<(String, i64, i64)> = None;
    while let Some(row) = rows.next()? {
        let (key, ms, file): (String, i64, i64) = (row.get(0)?, row.get(1)?, row.get(2)?);
        if let Some((before, length, other)) = &last
            && *before == key
            && ms - length <= SAME_LENGTH_MS
            && *other != file
        {
            groups.join(*other, file);
        }
        last = Some((key, ms, file));
    }

    let linked: Vec<i64> = groups.0.keys().copied().collect();
    let mut songs = BTreeMap::<i64, Vec<i64>>::new();
    for file in linked {
        songs.entry(groups.root(file)).or_default().push(file);
    }

    let mut copy = tx.prepare(
        "SELECT t.title, t.artist_credit, f.path, a.id, a.title, artist.id, artist.name
         FROM main.file f JOIN main.track t ON t.id = f.track_id
         JOIN main.album a ON a.id = t.album_id
         JOIN main.artist ON artist.id = a.artist_id WHERE f.id = ?1",
    )?;
    let mut copies = |files: &[i64]| -> rusqlite::Result<Vec<Copy>> {
        let mut copies = files
            .iter()
            .map(|file| {
                copy.query_row([file], |row| {
                    Ok(Copy {
                        title: row.get(0)?,
                        credit: row.get(1)?,
                        path: row.get(2)?,
                        album_id: row.get(3)?,
                        album: row.get(4)?,
                        artist_id: row.get(5)?,
                        album_artist: row.get(6)?,
                    })
                })
            })
            .collect::<rusqlite::Result<Vec<_>>>()?;
        copies.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(copies)
    };
    for (name, two_artists) in [
        ("songs_owned_twice", false),
        ("songs_under_two_album_artists", true),
    ] {
        write!(out, ",\"{name}\":")?;
        let mut list = List::open(out, "songs")?;
        for files in songs.values() {
            let copies = copies(files)?;
            let Some(first) = copies.first() else {
                continue;
            };
            if copies.iter().all(|c| c.album_id == first.album_id)
                || (two_artists && copies.iter().all(|c| c.artist_id == first.artist_id))
            {
                continue;
            }
            let files: Vec<Value> = copies
                .iter()
                .map(|c| {
                    json!({
                        "path": c.path, "album_id": c.album_id, "album": c.album,
                        "album_artist": c.album_artist
                    })
                })
                .collect();
            list.push(&json!({"title": first.title, "artist": first.credit, "files": files}))?;
        }
        list.close()?;
    }
    Ok(())
}
