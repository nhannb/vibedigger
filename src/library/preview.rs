//! Read-only reconciliation. Never open the application pool here: opening it
//! runs migrations. Only a temporary copy of one artist's tracks is relinked.
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, Transaction, params};
use serde_json::{Value, json};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

mod summary;

use super::{
    catalogue, home,
    tags::{SongTags, release_year},
};
use crate::rules::{discography::name_key, editions::family_key, songs::song_key};

/// Output is one JSON object per artist, and then one with the summary. The
/// callback reads a file's tags, and can also supply them from an offline
/// inventory. With `every_tag` the artist lines compare folder-only editions
/// and the summary compares the tags of every file. Without it the callback is
/// never called. In `music` itself only the names are looked at.
pub fn report(
    database: &Path,
    music: &Path,
    every_tag: bool,
    tags: impl Fn(i64, &str) -> Option<SongTags>,
    mut output: impl Write,
) -> anyhow::Result<()> {
    let mut c = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = c.transaction()?;
    tx.execute_batch(
        "CREATE TEMP TABLE track AS SELECT * FROM main.track WHERE 0;
      CREATE UNIQUE INDEX temp.by_id ON track(id);
      CREATE INDEX temp.by_album ON track(album_id);
      CREATE INDEX temp.by_song ON track(song_id);",
    )?;
    summary::folder_tags::prepare(&tx)?;
    let mut artists = tx.prepare("SELECT id,name FROM artist ORDER BY id")?;
    let mut rows = artists.query([])?;
    while let Some(row) = rows.next()? {
        let artist: i64 = row.get(0)?;
        let name: String = row.get(1)?;
        tx.execute("DELETE FROM temp.track", [])?;
        tx.execute(
            "INSERT INTO temp.track SELECT t.* FROM main.track t
             JOIN album a ON a.id=t.album_id WHERE a.artist_id=?1",
            [artist],
        )?;
        let before = covered(&tx)?;
        catalogue::link_songs(&tx, artist)?;
        let after = covered(&tx)?;
        let mut changes = BTreeMap::new();
        for &id in before.symmetric_difference(&after) {
            let (album, title, release, target): (i64, String, String, bool) = tx.query_row(
                "SELECT album_id,t.title,a.title,a.is_target FROM track t
                 JOIN album a ON a.id=t.album_id WHERE t.id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?;
            changes
                .entry(album)
                .or_insert_with(Vec::new)
                .push((id, title, release, target));
        }
        let mut impact = Vec::new();
        for (album, tracks) in changes {
            let elsewhere = home::elsewhere(&tx, album)?;
            let complete = home::songs_to_complete(&tx, album)?;
            for (id, title, release, target) in tracks {
                let state = if after.contains(&id) {
                    "confirmed"
                } else if elsewhere.get(&id).is_some_and(|e| e.unsure) {
                    "review"
                } else {
                    "unconfirmed"
                };
                impact.push(json!({
                    "album_id": album, "album": release, "track_id": id, "title": title,
                    "target": target, "after": state,
                    "in_completion": !elsewhere.contains_key(&id) && complete.contains(&home::home_of(&tx,id)?)
                }));
            }
        }
        // All that it says rests on tags, so without them it is left out.
        let local = every_tag
            .then(|| editions(&tx, artist, &tags))
            .transpose()?;
        let links: i64 = tx.query_row(
            "SELECT count(*) FROM temp.track t JOIN main.track m ON t.id=m.id
             WHERE t.song_id IS NOT m.song_id",
            [],
            |r| r.get(0),
        )?;
        let mut report = json!({
            "artist_id": artist, "artist": name, "links_changed": links,
            "covered_elsewhere_before": before.len(), "covered_elsewhere_after": after.len(),
            "changes": impact
        });
        if let Some(local) = local {
            report["local"] = local.into();
        }
        writeln!(output, "{report}")?;
    }
    summary::write(&tx, music, every_tag.then_some(&tags), &mut output)?;
    output.flush()?;
    Ok(())
}

/// Count each catalogue position once, even if several other albums own it.
fn covered(tx: &Transaction<'_>) -> rusqlite::Result<BTreeSet<i64>> {
    tx.prepare_cached(
        "SELECT t.id FROM track t WHERE t.song_id IS NOT NULL
        AND NOT EXISTS (SELECT 1 FROM file WHERE track_id=t.id)
        AND EXISTS (SELECT 1 FROM track u JOIN file f ON f.track_id=u.id
          WHERE u.song_id=t.song_id AND u.album_id!=t.album_id AND f.missing_since IS NULL)",
    )?
    .query_map([], |r| r.get(0))?
    .collect()
}

#[derive(Default)]
struct Evidence {
    files: usize,
    unreadable: usize,
    release_ids: BTreeSet<String>,
    tagged: usize,
    years: BTreeSet<i64>,
}

impl Evidence {
    fn release(&self) -> Option<&str> {
        if self.release_ids.len() == 1 && self.files == self.tagged {
            self.release_ids.first().map(String::as_str)
        } else {
            None
        }
    }
}

/// Looser than an identity key. Only used to find candidates to inspect.
fn candidate_key(title: &str) -> String {
    let title = family_key(&song_key(title)).replace("(original soundtrack)", "");
    name_key(
        &title
            .nfd()
            .filter(|c| !is_combining_mark(*c))
            .collect::<String>(),
    )
}

fn editions(
    tx: &Transaction<'_>,
    artist: i64,
    tags: &impl Fn(i64, &str) -> Option<SongTags>,
) -> rusqlite::Result<Vec<Value>> {
    let mut evidence = BTreeMap::<i64, Evidence>::new();
    let mut files = tx.prepare(
        "SELECT t.album_id,f.id,f.path FROM track t JOIN album a ON a.id=t.album_id
        JOIN file f ON f.track_id=t.id WHERE a.source IS NULL AND f.missing_since IS NULL",
    )?;
    let mut rows = files.query([])?;
    while let Some(r) = rows.next()? {
        let e = evidence.entry(r.get(0)?).or_default();
        e.files += 1;
        let file: i64 = r.get(1)?;
        let tag = tags(file, r.get_ref(2)?.as_str()?);
        summary::folder_tags::remember(tx, file, tag.as_ref())?;
        let Some(tag) = tag else {
            e.unreadable += 1;
            continue;
        };
        if let Some(id) = tag.release_mbid {
            e.release_ids.insert(id.to_ascii_lowercase());
            e.tagged += 1;
        }
        e.years
            .extend(tag.original_date.as_deref().and_then(release_year));
    }
    if evidence.is_empty() {
        return Ok(Vec::new());
    }
    let albums = catalogue::albums(tx, artist)?;
    let mut out = Vec::new();
    for here in &albums {
        let Some(e) = evidence.get(&here.id) else {
            continue;
        };
        let key = candidate_key(&here.release.title);
        let mut candidates = Vec::new();
        for other in &albums {
            if other.id == here.id {
                continue;
            }
            let same_id = e
                .release()
                .is_some_and(|id| evidence.get(&other.id).and_then(Evidence::release) == Some(id));
            let similar = key == candidate_key(&other.release.title);
            let grouped = here.family.is_some() && here.family == other.family;
            // A translated title can still have the same recordings in order.
            // Short releases cannot establish this on their own.
            if !same_id && !similar && !grouped && e.files < 5 {
                continue;
            }
            let year = other.release.date.as_deref().and_then(release_year);
            let original = year.is_some_and(|y| e.years.contains(&y));
            let overlap = compare(tx, here.id, other.id)?;
            let aligned = e.files >= 5 && overlap.ids * 5 >= e.files * 4;
            if !same_id && !similar && !grouped && !aligned {
                continue;
            }
            let same_year =
                year.is_some() && year == here.release.date.as_deref().and_then(release_year);
            let decision = if same_id {
                "same release ID"
            } else if grouped {
                "already grouped"
            } else if aligned
                || (similar && (original || same_year || overlap.ids >= 3 || overlap.titles >= 3))
            {
                "related edition"
            } else {
                "review"
            };
            candidates.push(json!({
                "id": other.id, "title": other.release.title, "date": other.release.date,
                "source": other.release.source, "tracks": other.release.tracks,
                "locked": other.is_locked, "target": other.is_target,
                "lock_conflict": here.is_locked && other.is_locked && !grouped,
                "classification": decision, "original_year_matches": original,
                "shared_recordings": overlap.shared, "ids_at_position": overlap.ids,
                "titles_at_position": overlap.titles, "conflicting_ids_at_position": overlap.conflicts
            }));
        }
        out.push(json!({
            "id": here.id, "title": here.release.title, "date": here.release.date,
            "files": e.files, "unreadable": e.unreadable, "release_id": e.release(),
            "distinct_release_ids": e.release_ids.len(), "original_years": e.years,
            "locked": here.is_locked, "target": here.is_target, "candidates": candidates
        }));
    }
    Ok(out)
}

#[derive(Default)]
struct Overlap {
    shared: usize,
    ids: usize,
    titles: usize,
    conflicts: usize,
}

fn compare(tx: &Transaction<'_>, local: i64, other: i64) -> rusqlite::Result<Overlap> {
    let mut stmt = tx.prepare_cached(
        "SELECT t.title,u.title,
         t.recording_mbid=u.recording_mbid COLLATE NOCASE, t.isrc=u.isrc COLLATE NOCASE,
         EXISTS (SELECT 1 FROM track s WHERE s.album_id=?2 AND s.song_id=t.song_id)
         FROM track t LEFT JOIN track u ON u.id=(SELECT min(id) FROM track
           WHERE album_id=?2 AND disc=t.disc AND number=t.number)
         WHERE t.album_id=?1 AND EXISTS(SELECT 1 FROM file WHERE track_id=t.id AND missing_since IS NULL)")?;
    let mut rows = stmt.query(params![local, other])?;
    let mut result = Overlap::default();
    while let Some(row) = rows.next()? {
        result.shared += usize::from(row.get::<_, bool>(4)?);
        let Some(title) = row.get::<_, Option<String>>(1)? else {
            continue;
        };
        result.titles += usize::from(name_key(row.get_ref(0)?.as_str()?) == name_key(&title));
        let ids: [Option<bool>; 2] = [row.get(2)?, row.get(3)?];
        if ids.contains(&Some(true)) {
            result.ids += 1;
        } else if ids.contains(&Some(false)) {
            result.conflicts += 1;
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alternate_titles_only_expand_the_candidate_list() {
        assert_eq!(candidate_key("Sì (Deluxe)"), candidate_key("Si"));
        assert_eq!(
            candidate_key("Moon (Original Soundtrack) (Bonus Edition)"),
            candidate_key("Moon (Bonus Edition)")
        );
        assert_eq!(candidate_key("Snow (feat. Guest)"), candidate_key("Snow"));
        assert_ne!(candidate_key("Snow (Live)"), candidate_key("Snow"));
    }

    #[test]
    fn incomplete_or_mixed_tags_do_not_establish_a_release_id() {
        let mut e = Evidence {
            files: 2,
            tagged: 1,
            release_ids: BTreeSet::from(["one".into()]),
            ..Default::default()
        };
        assert_eq!(e.release(), None);
        e.tagged = 2;
        e.release_ids.insert("two".into());
        assert_eq!(e.release(), None);
    }
}
