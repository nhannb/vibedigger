//! Folders whose files disagree in what an album is made of. Only the distinct
//! values of each folder are kept, in a temporary table.

use std::io::Write;

use rusqlite::{Transaction, params};
use serde_json::{Value, json};

use super::{List, album_folder};
use crate::library::tags::{SongTags, release_year};

/// The tags that are compared, in the order in which they are listed.
const NAMES: [&str; 4] = ["album", "album_artist", "year", "release_id"];
const RELEASE_ID: i64 = 3;

/// A folder, and each tag it disagrees in with that tag's values.
type Disagreement = (String, Vec<(i64, Vec<Value>)>);

/// Reads the tags of every file and writes the three entries about them.
pub fn write(
    tx: &Transaction<'_>,
    tags: &impl Fn(i64, &str) -> Option<SongTags>,
    out: &mut impl Write,
) -> anyhow::Result<()> {
    // An empty value stands for no value: a tag that is read is never empty.
    tx.execute_batch(
        "CREATE TEMP TABLE tag (folder TEXT NOT NULL, name INTEGER NOT NULL, value TEXT NOT NULL,
             files INTEGER NOT NULL, PRIMARY KEY (folder, name, value)) WITHOUT ROWID;",
    )?;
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
    while let Some(row) = rows.next()? {
        let path = row.get_ref(1)?.as_str()?;
        let Some(tag) = tags(row.get(0)?, path) else {
            list.push(&json!(path))?;
            continue;
        };
        let year = tag.date.as_deref().and_then(release_year);
        let values = [
            tag.album,
            tag.album_artist,
            year.map(|year| year.to_string()),
            tag.release_mbid.map(|id| id.to_ascii_lowercase()),
        ];
        for (name, value) in (0_i64..).zip(values) {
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
    // The folder being gathered, and its tags with their values.
    let mut folder: Option<Disagreement> = None;
    let entry = |(folder, tags): Disagreement| {
        let tags: Vec<Value> = tags
            .into_iter()
            .map(|(name, values)| {
                let name = usize::try_from(name).ok().and_then(|i| NAMES.get(i));
                json!({"tag": name, "values": values})
            })
            .collect();
        json!({"folder": folder, "tags": tags})
    };
    while let Some(row) = rows.next()? {
        let (here, name, value): (String, i64, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
        let value = json!({
            "value": Some(value).filter(|value| !value.is_empty()),
            "files": row.get::<_, i64>(3)?,
        });
        if folder.as_ref().is_none_or(|(before, _)| *before != here)
            && let Some(done) = folder.replace((here, Vec::new()))
        {
            list.push(&entry(done))?;
        }
        let (_, tags) = folder.get_or_insert_default();
        match tags.last_mut() {
            Some((last, values)) if *last == name => values.push(value),
            _ => tags.push((name, vec![value])),
        }
    }
    if let Some(done) = folder {
        list.push(&entry(done))?;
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
    let mut release: Option<(String, Vec<String>)> = None;
    let entry =
        |(id, folders): (String, Vec<String>)| json!({"release_id": id, "folders": folders});
    while let Some(row) = rows.next()? {
        let (id, folder): (String, String) = (row.get(0)?, row.get(1)?);
        match &mut release {
            Some((last, folders)) if *last == id => folders.push(folder),
            _ => {
                if let Some(done) = release.replace((id, vec![folder])) {
                    list.push(&entry(done))?;
                }
            }
        }
    }
    if let Some(done) = release {
        list.push(&entry(done))?;
    }
    list.close()?;
    Ok(())
}
