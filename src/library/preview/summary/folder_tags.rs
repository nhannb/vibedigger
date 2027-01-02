//! Folders whose files disagree in what an album is made of. Only the distinct
//! values of each folder are kept, in a temporary table.

use std::io::Write;

use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::json;

use super::{List, album_folder};
use crate::library::tags::{SongTags, release_year};

/// The tags that are compared, in the order in which they are listed.
const NAMES: [&str; 4] = ["album", "album_artist", "year", "release_id"];
const RELEASE_ID: i64 = 3;

/// Makes the temporary tables. Before this, nothing can be remembered.
pub fn prepare(tx: &Transaction<'_>) -> rusqlite::Result<()> {
    // `seen` holds what was read already, so that no file is read twice.
    // In `tag` an empty value stands for no value: a tag that is read is never empty.
    tx.execute_batch(
        "CREATE TEMP TABLE seen (file INTEGER PRIMARY KEY, readable INTEGER NOT NULL,
             album TEXT, album_artist TEXT, year TEXT, release_id TEXT);
         CREATE TEMP TABLE tag (folder TEXT NOT NULL, name INTEGER NOT NULL, value TEXT NOT NULL,
             files INTEGER NOT NULL, PRIMARY KEY (folder, name, value)) WITHOUT ROWID;",
    )
}

/// Keeps what was read of one file, or that it could not be read.
pub fn remember(tx: &Transaction<'_>, file: i64, tags: Option<&SongTags>) -> rusqlite::Result<()> {
    let [album, album_artist, year, release_id] = tags.map(values).unwrap_or_default();
    tx.prepare_cached("INSERT OR IGNORE INTO temp.seen VALUES (?1, ?2, ?3, ?4, ?5, ?6)")?
        .execute(params![
            file,
            tags.is_some(),
            album,
            album_artist,
            year,
            release_id
        ])?;
    Ok(())
}

/// The compared values, in the order of `NAMES`.
fn values(tags: &SongTags) -> [Option<String>; 4] {
    let year = tags.date.as_deref().and_then(release_year);
    [
        tags.album.clone(),
        tags.album_artist.clone(),
        year.map(|year| year.to_string()),
        tags.release_mbid.as_ref().map(|id| id.to_ascii_lowercase()),
    ]
}

/// Reads the tags of every file not read yet, and writes the three entries
/// about them.
pub fn write(
    tx: &Transaction<'_>,
    tags: &impl Fn(i64, &str) -> Option<SongTags>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    read(tx, tags, out)?;
    disagreements(tx, out)?;
    shared_releases(tx, out)
}

/// Keeps each file's values, and writes the files that cannot be read. Nothing
/// is known about those, so they are not counted as files without a value.
fn read(
    tx: &Transaction<'_>,
    tags: &impl Fn(i64, &str) -> Option<SongTags>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    write!(out, ",\"unreadable_files\":")?;
    let mut list = List::open(out, "files")?;
    let mut files =
        tx.prepare("SELECT id, path FROM main.file WHERE missing_since IS NULL ORDER BY path")?;
    let mut keep = tx.prepare(
        "INSERT INTO temp.tag VALUES (?1, ?2, ?3, 1)
         ON CONFLICT DO UPDATE SET files = files + 1",
    )?;
    let mut rows = files.query([])?;
    let mut seen = tx.prepare(
        "SELECT readable, album, album_artist, year, release_id FROM temp.seen WHERE file = ?1",
    )?;
    while let Some(row) = rows.next()? {
        let file: i64 = row.get(0)?;
        let path = row.get_ref(1)?.as_str()?;
        let before = seen
            .query_row([file], |seen| {
                let readable: bool = seen.get(0)?;
                let found = [seen.get(1)?, seen.get(2)?, seen.get(3)?, seen.get(4)?];
                Ok(readable.then_some(found))
            })
            .optional()?;
        let found = match before {
            Some(found) => found,
            None => tags(file, path).as_ref().map(values),
        };
        let Some(found) = found else {
            list.push(&json!(path))?;
            continue;
        };
        for (name, value) in (0_i64..).zip(found) {
            keep.execute(params![album_folder(path), name, value.unwrap_or_default()])?;
        }
    }
    list.close()?;
    Ok(())
}

fn disagreements(tx: &Transaction<'_>, out: &mut impl Write) -> anyhow::Result<()> {
    write!(out, ",\"folders_with_different_tags\":")?;
    let mut list = List::open(out, "folders")?;
    // Only the tags with two or more values in a folder.
    let mut stmt = tx.prepare(
        "SELECT folder, name, value, files FROM temp.tag
         WHERE (folder, name) IN
             (SELECT folder, name FROM temp.tag GROUP BY folder, name HAVING count(*) > 1)
         ORDER BY folder, name, value",
    )?;
    let mut rows = stmt.query([])?;
    // Values are written as they are read: one folder can hold very many.
    let mut open: Option<(String, i64)> = None;
    while let Some(row) = rows.next()? {
        let (folder, name, value): (String, i64, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
        let value = json!({
            "value": Some(value).filter(|value| !value.is_empty()),
            "files": row.get::<_, i64>(3)?,
        });
        let label = json!(usize::try_from(name).ok().and_then(|i| NAMES.get(i)));
        match &open {
            Some((last, tag)) if *last == folder && *tag == name => write!(list.out, ",{value}")?,
            Some((last, _)) if *last == folder => {
                write!(list.out, "]}},{{\"tag\":{label},\"values\":[{value}")?;
            }
            _ => {
                if open.is_some() {
                    write!(list.out, "]}}]}}")?;
                }
                let folder = json!(folder);
                let out = list.item()?;
                write!(out, "{{\"folder\":{folder},\"tags\":[")?;
                write!(out, "{{\"tag\":{label},\"values\":[{value}")?;
            }
        }
        open = Some((folder, name));
    }
    if open.is_some() {
        write!(list.out, "]}}]}}")?;
    }
    list.close()?;
    Ok(())
}

/// Release IDs that files of two or more folders have.
fn shared_releases(tx: &Transaction<'_>, out: &mut impl Write) -> anyhow::Result<()> {
    write!(out, ",\"release_ids_in_several_folders\":")?;
    let mut list = List::open(out, "releases")?;
    let mut stmt = tx.prepare(
        "SELECT value, folder FROM temp.tag WHERE name = ?1 AND value IN
             (SELECT value FROM temp.tag WHERE name = ?1 AND value != ''
              GROUP BY value HAVING count(*) > 1)
         ORDER BY value, folder",
    )?;
    let mut rows = stmt.query([RELEASE_ID])?;
    let mut open: Option<String> = None;
    while let Some(row) = rows.next()? {
        let (id, folder): (String, String) = (row.get(0)?, row.get(1)?);
        let folder = json!(folder);
        if open.as_ref() == Some(&id) {
            write!(list.out, ",{folder}")?;
            continue;
        }
        if open.is_some() {
            write!(list.out, "]}}")?;
        }
        let release = json!(id);
        let out = list.item()?;
        write!(out, "{{\"release_id\":{release},\"folders\":[{folder}")?;
        open = Some(id);
    }
    if open.is_some() {
        write!(list.out, "]}}")?;
    }
    list.close()?;
    Ok(())
}
