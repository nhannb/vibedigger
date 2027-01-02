//! Storing what providers list, next to what the music folder holds.

use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, Transaction, params};

use super::scan::unix_now;
use crate::contracts::{Release, ReleaseSong};
use crate::rules::discography::{ReleaseKind, clearly_other_size, name_key, same_release};
use crate::rules::editions::{edition_to_complete, families, family_key, is_reissue};
use crate::rules::songs::{Track, group_songs, song_key};

/// An album with the release it is, if a provider lists it.
pub struct Row {
    pub id: i64,
    /// For an album that no provider lists, `source` and `id` are empty, and
    /// `tracks` counts the songs here.
    pub release: Release,
    pub family: Option<i64>,
    pub has_files: bool,
    /// Songs that have a file.
    pub files: u32,
    pub is_target: bool,
    pub is_locked: bool,
    pub allow_copies: bool,
    pub songs_checked: bool,
    /// The user opened it from a search, or imported it.
    pub is_added: bool,
}

impl Row {
    fn is_listed(&self) -> bool {
        !self.release.source.is_empty()
    }
}

/// An artist's albums, in the order in which they were stored.
pub fn albums(c: &Connection, artist: i64) -> rusqlite::Result<Vec<Row>> {
    c.prepare_cached(
        "SELECT id, coalesce(source, ''), coalesce(source_id, ''), title, kind, release_date,
                coalesce(track_count, (SELECT count(*) FROM track WHERE album_id = album.id)),
                explicit, cover_url, also, family_id,
                (SELECT count(DISTINCT track.id) FROM track
                 JOIN file ON file.track_id = track.id WHERE album_id = album.id),
                is_target, edition_locked, allow_copies, songs_checked_at IS NOT NULL,
                is_added
         FROM album WHERE artist_id = ?1 ORDER BY id",
    )?
    .query_map([artist], |row| {
        let also: Option<String> = row.get(9)?;
        let tracks: u32 = row.get(6)?;
        Ok(Row {
            id: row.get(0)?,
            release: Release {
                source: row.get(1)?,
                id: row.get(2)?,
                title: row.get(3)?,
                kind: kind(row.get_ref(4)?.as_str()?),
                date: row.get(5)?,
                tracks: Some(tracks).filter(|n| *n > 0),
                explicit: row.get(7)?,
                cover_url: row.get(8)?,
                also: also.map(|text| list(&text)).unwrap_or_default(),
            },
            family: row.get(10)?,
            has_files: row.get::<_, u32>(11)? > 0,
            files: row.get(11)?,
            is_target: row.get(12)?,
            is_locked: row.get(13)?,
            allow_copies: row.get(14)?,
            songs_checked: row.get(15)?,
            is_added: row.get(16)?,
        })
    })?
    .collect()
}

fn kind(text: &str) -> ReleaseKind {
    match text {
        "ep" => ReleaseKind::Ep,
        "single" => ReleaseKind::Single,
        "compilation" => ReleaseKind::Compilation,
        _ => ReleaseKind::Album,
    }
}

/// A JSON list of texts, as this module wrote it.
pub fn list(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_default()
}

pub fn list_text(items: &[String]) -> Option<String> {
    (!items.is_empty()).then(|| serde_json::json!(items).to_string())
}

/// Makes the artist's albums match what the providers list now.
///
/// An album with files is linked to its release, never removed. Releases from
/// `silent`, the providers that did not answer, stay as they are.
pub fn store_releases(
    tx: &Transaction<'_>,
    artist: i64,
    releases: &[Release],
    silent: &[String],
) -> rusqlite::Result<()> {
    let rows = albums(tx, artist)?;
    let by_id: HashMap<(&str, &str), i64> = rows
        .iter()
        .filter(|row| row.is_listed())
        .map(|row| {
            (
                (row.release.source.as_str(), row.release.id.as_str()),
                row.id,
            )
        })
        .collect();
    let mut placed: HashSet<i64> = HashSet::new();
    let mut unplaced = Vec::new();
    for release in releases {
        match by_id.get(&(release.source.as_str(), release.id.as_str())) {
            Some(&id) if placed.insert(id) => update(tx, id, release)?,
            // A provider can repeat a release.
            Some(_) => {}
            None => unplaced.push(release),
        }
    }
    let mut left: Vec<&Row> = rows
        .iter()
        .filter(|row| !placed.contains(&row.id) && !silent.contains(&row.release.source))
        .collect();
    let mut added: HashSet<(&str, &str)> = HashSet::new();
    for release in unplaced {
        if !added.insert((&release.source, &release.id)) {
            continue;
        }
        let same = left
            .iter()
            .position(|row| row.has_files && can_be(&row.release, release));
        match same {
            Some(i) => {
                let row = left.swap_remove(i);
                // These are the songs of the release it was linked to before.
                tx.execute(
                    "UPDATE album SET songs_checked_at = NULL WHERE id = ?1",
                    [row.id],
                )?;
                update(tx, row.id, release)?;
            }
            None => {
                insert(tx, artist, release)?;
            }
        }
    }
    for row in left.iter().filter(|row| row.is_listed() && !row.is_added) {
        if row.has_files || row.is_locked || row.allow_copies {
            tx.execute(
                "UPDATE album SET source = NULL, source_id = NULL, track_count = NULL
                 WHERE id = ?1",
                [row.id],
            )?;
        } else {
            tx.execute("DELETE FROM album WHERE id = ?1", [row.id])?;
        }
    }
    choose_targets(tx, artist)
}

/// Whether an album in the folder can be this release. It may lack songs, but
/// a whole album is not its title-track single.
fn can_be(here: &Release, release: &Release) -> bool {
    let is_too_big = here.tracks >= Some(6) && release.tracks.is_some_and(|n| n <= 3);
    same_release(here, release) && !is_too_big
}

fn update(tx: &Transaction<'_>, id: i64, release: &Release) -> rusqlite::Result<()> {
    // The number of songs read one by one is better than a missing one.
    tx.prepare_cached(
        "UPDATE album SET source = ?2, source_id = ?3, title = ?4, title_key = ?5, kind = ?6,
             release_date = coalesce(?7, release_date), track_count = coalesce(?8, track_count),
             explicit = ?9, cover_url = ?10, also = ?11
         WHERE id = ?1",
    )?
    .execute(params![
        id,
        release.source,
        release.id,
        release.title,
        name_key(&release.title),
        release.kind.as_str(),
        release.date,
        release.tracks,
        release.explicit,
        release.cover_url,
        list_text(&release.also),
    ])?;
    Ok(())
}

fn insert(tx: &Transaction<'_>, artist: i64, release: &Release) -> rusqlite::Result<i64> {
    tx.prepare_cached(
        "INSERT INTO album (artist_id, source, source_id, title, title_key, kind, release_date,
                            track_count, explicit, cover_url, also)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) RETURNING id",
    )?
    .query_row(
        params![
            artist,
            release.source,
            release.id,
            release.title,
            name_key(&release.title),
            release.kind.as_str(),
            release.date,
            release.tracks,
            release.explicit,
            release.cover_url,
            list_text(&release.also),
        ],
        |row| row.get(0),
    )
}

/// Adds one release that the user chose, or finds it. It stays, whatever the
/// providers list later.
pub fn add_release(tx: &Transaction<'_>, artist: i64, release: &Release) -> rusqlite::Result<i64> {
    let rows = albums(tx, artist)?;
    add(tx, artist, release, find_in(&rows, release))
}

/// The same, but another provider's edition does not count as this release.
pub fn add_exactly(tx: &Transaction<'_>, artist: i64, release: &Release) -> rusqlite::Result<i64> {
    let rows = albums(tx, artist)?;
    let id = (&release.source, &release.id);
    let here = rows
        .iter()
        .find(|row| (&row.release.source, &row.release.id) == id);
    add(
        tx,
        artist,
        release,
        here.or_else(|| in_folder(&rows, release)),
    )
}

fn add(
    tx: &Transaction<'_>,
    artist: i64,
    release: &Release,
    here: Option<&Row>,
) -> rusqlite::Result<i64> {
    let id = match here {
        Some(row) if row.is_listed() => row.id,
        Some(row) => {
            update(tx, row.id, release)?;
            row.id
        }
        None => insert(tx, artist, release)?,
    };
    tx.execute("UPDATE album SET is_added = 1 WHERE id = ?1", [id])?;
    choose_targets(tx, artist)?;
    Ok(id)
}

/// An album of the artist that is this release, perhaps from another provider.
pub fn find_release(
    c: &Connection,
    artist: i64,
    release: &Release,
) -> rusqlite::Result<Option<i64>> {
    Ok(find_in(&albums(c, artist)?, release).map(|row| row.id))
}

fn find_in<'a>(rows: &'a [Row], release: &Release) -> Option<&'a Row> {
    let id = (&release.source, &release.id);
    let same = |row: &&Row| {
        row.is_listed()
            && row.release.kind == release.kind
            && same_release(&row.release, release)
            && !clearly_other_size(&row.release, release)
    };
    rows.iter()
        .find(|row| (&row.release.source, &row.release.id) == id)
        .or_else(|| rows.iter().find(same))
        .or_else(|| in_folder(rows, release))
}

/// An album that no provider was found for yet, and that can be this release.
fn in_folder<'a>(rows: &'a [Row], release: &Release) -> Option<&'a Row> {
    { rows.iter() }.find(|row| !row.is_listed() && row.has_files && can_be(&row.release, release))
}

/// Groups the artist's editions into albums, and chooses the edition of each
/// that downloads should complete. The user's own choice stands.
pub fn choose_targets(tx: &Transaction<'_>, artist: i64) -> rusqlite::Result<()> {
    let rows = albums(tx, artist)?;
    let releases: Vec<Release> = rows.iter().map(|row| row.release.clone()).collect();
    // All at once would break the rule of one target for each family.
    tx.prepare_cached("UPDATE album SET is_target = 0 WHERE artist_id = ?1")?
        .execute([artist])?;
    let mut change =
        tx.prepare_cached("UPDATE album SET family_id = ?2, is_target = ?3 WHERE id = ?1")?;
    for family in join_reissues(tx, &rows, families(&releases))? {
        let target = target(&rows, &family);
        let family_id = family.iter().map(|&i| rows[i].id).min();
        for i in family {
            change.execute(params![rows[i].id, family_id, Some(i) == target])?;
        }
    }
    Ok(())
}

/// Joins albums of one title that hold the same songs. Call [`link_songs`]
/// first, which finds these.
fn join_reissues(
    c: &Connection,
    rows: &[Row],
    groups: Vec<Vec<usize>>,
) -> rusqlite::Result<Vec<Vec<usize>>> {
    // Only titles that are there twice need a look at their songs.
    let mut titles: HashMap<String, usize> = HashMap::new();
    for group in &groups {
        let keys: HashSet<String> = { group.iter() }
            .map(|&i| name_key(&family_key(&rows[i].release.title)))
            .collect();
        for key in keys {
            *titles.entry(key).or_default() += 1;
        }
    }
    let mut songs: HashMap<usize, HashSet<i64>> = HashMap::new();
    for &i in groups.iter().flatten() {
        let key = name_key(&family_key(&rows[i].release.title));
        if titles[&key] > 1 && rows[i].songs_checked {
            let found = c
                .prepare_cached("SELECT coalesce(song_id, id) FROM track WHERE album_id = ?1")?
                .query_map([rows[i].id], |row| row.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            songs.insert(i, found);
        }
    }
    let is_one = |a: usize, b: usize| {
        let (Some(one), Some(other)) = (songs.get(&a), songs.get(&b)) else {
            return false;
        };
        let shared = one.intersection(other).count();
        let smaller = one.len().min(other.len());
        is_reissue(&rows[a].release, &rows[b].release, shared, smaller)
    };
    let mut albums: Vec<Vec<usize>> = Vec::new();
    for group in groups {
        let known = { albums.iter_mut() }
            .find(|album| album.iter().any(|&a| group.iter().any(|&b| is_one(a, b))));
        match known {
            Some(album) => album.extend(group),
            None => albums.push(group),
        }
    }
    Ok(albums)
}

fn target(rows: &[Row], family: &[usize]) -> Option<usize> {
    if let Some(&locked) = family.iter().find(|&&i| rows[i].is_locked) {
        return Some(locked);
    }
    // What the folder holds can be a part of an album. A listed release is whole.
    let mut candidates: Vec<usize> = family.to_vec();
    if family.iter().any(|&i| rows[i].is_listed()) {
        candidates.retain(|&i| rows[i].is_listed());
    }
    // Once there are files, the edition with the most of them stays, so that
    // nothing moves because a service lists a fuller one.
    let most = candidates.iter().map(|&i| rows[i].files).max()?;
    if most > 0 {
        candidates.retain(|&i| rows[i].files == most);
        if let Some(&kept) = candidates.iter().find(|&&i| rows[i].is_target) {
            return Some(kept);
        }
    }
    let releases: Vec<Release> = candidates
        .iter()
        .map(|&i| rows[i].release.clone())
        .collect();
    edition_to_complete(&releases).map(|i| candidates[i])
}

/// Stores a release's songs, keeping the ones that have files.
pub fn store_songs(
    tx: &Transaction<'_>,
    album: i64,
    songs: &[ReleaseSong],
) -> rusqlite::Result<()> {
    struct Known {
        id: i64,
        disc: u32,
        number: Option<u32>,
        key: String,
        recording: Option<String>,
        has_file: bool,
    }
    let mut known: Vec<Known> = tx
        .prepare_cached(
            "SELECT id, disc, number, title, recording_mbid,
                    EXISTS (SELECT 1 FROM file WHERE track_id = track.id)
             FROM track WHERE album_id = ?1 ORDER BY id",
        )?
        .query_map([album], |row| {
            Ok(Known {
                id: row.get(0)?,
                disc: row.get(1)?,
                number: row.get(2)?,
                key: song_key(row.get_ref(3)?.as_str()?),
                recording: row.get(4)?,
                has_file: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    for song in songs {
        let key = song_key(&song.title);
        let same_place = |k: &Known| k.disc == song.disc && k.number == Some(song.number);
        // An album can hold one song twice, so the place counts first.
        let found = known
            .iter()
            .position(|k| k.key == key && same_place(k))
            .or_else(|| {
                known.iter().position(|k| {
                    k.key == key || (k.recording.is_some() && k.recording == song.recording_mbid)
                })
            });
        let id = found.map(|i| known.swap_remove(i).id);
        tx.prepare_cached(
            "INSERT INTO track (id, album_id, artist_credit, title, disc, number, duration_ms,
                                recording_mbid, isrc)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (id) DO UPDATE SET
                 artist_credit = excluded.artist_credit, title = excluded.title,
                 disc = excluded.disc, number = excluded.number,
                 duration_ms = coalesce(excluded.duration_ms, duration_ms),
                 recording_mbid = coalesce(excluded.recording_mbid, recording_mbid),
                 isrc = coalesce(excluded.isrc, isrc)",
        )?
        .execute(params![
            id,
            album,
            song.artist,
            song.title,
            song.disc,
            song.number,
            song.duration_ms
                .map(|ms| i64::try_from(ms).unwrap_or(i64::MAX)),
            song.recording_mbid,
            song.isrc,
        ])?;
    }
    // An empty list says nothing about the songs that were known before.
    let is_known = !songs.is_empty();
    for gone in known.iter().filter(|k| is_known && !k.has_file) {
        tx.prepare_cached("DELETE FROM track WHERE id = ?1")?
            .execute([gone.id])?;
    }
    tx.prepare_cached(
        "UPDATE album SET track_count = coalesce(?2, track_count), songs_checked_at = ?3
         WHERE id = ?1",
    )?
    .execute(params![
        album,
        is_known.then(|| i64::try_from(songs.len()).unwrap_or(i64::MAX)),
        unix_now()
    ])?;
    Ok(())
}

/// Finds the songs that the artist has on several releases.
pub fn link_songs(tx: &Transaction<'_>, artist: i64) -> rusqlite::Result<()> {
    struct Stored {
        id: i64,
        song: Option<i64>,
        title: String,
        artist: String,
        duration_ms: Option<u64>,
        recording_mbid: Option<String>,
        isrc: Option<String>,
    }
    let stored: Vec<Stored> = tx
        .prepare_cached(
            "SELECT track.id, song_id, track.title, artist_credit,
                    coalesce((SELECT max(duration_ms) FROM file WHERE track_id = track.id),
                             track.duration_ms),
                    recording_mbid, isrc
             FROM track JOIN album ON album.id = album_id WHERE artist_id = ?1 ORDER BY track.id",
        )?
        .query_map([artist], |row| {
            let duration_ms: Option<i64> = row.get(4)?;
            Ok(Stored {
                id: row.get(0)?,
                song: row.get(1)?,
                title: row.get(2)?,
                artist: row.get(3)?,
                duration_ms: duration_ms.and_then(|ms| u64::try_from(ms).ok()),
                recording_mbid: row.get(5)?,
                isrc: row.get(6)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let tracks: Vec<Track<'_>> = stored
        .iter()
        .map(|track| Track {
            title: &track.title,
            artist: &track.artist,
            duration_ms: track.duration_ms.filter(|ms| *ms > 0),
            recording_mbid: track.recording_mbid.as_deref(),
            isrc: track.isrc.as_deref(),
        })
        .collect();
    let firsts = group_songs(&tracks);
    let shared: HashSet<usize> = (0..firsts.len())
        .filter(|&i| firsts[i] != i)
        .map(|i| firsts[i])
        .collect();
    let mut change = tx.prepare_cached("UPDATE track SET song_id = ?2 WHERE id = ?1")?;
    for (track, first) in stored.iter().zip(firsts) {
        let song = shared.contains(&first).then(|| stored[first].id);
        if song != track.song {
            change.execute(params![track.id, song])?;
        }
    }
    Ok(())
}
