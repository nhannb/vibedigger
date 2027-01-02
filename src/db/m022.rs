//! The hook of migration 022: stores the folder of each album whose files all
//! lie in one that is its own.
//!
//! It has its own copy of the rules in `library::folder`. Those may change, and
//! what a released migration does may not.

use rusqlite::{OptionalExtension, Transaction, params};
use rusqlite_migration::HookResult;

const DEFAULT_TEMPLATE: &str = "{artist}/{year} - {album}/{disc}-{track} {title}";

pub fn store_folders(tx: &Transaction<'_>) -> HookResult {
    let template: Option<String> = tx
        .query_row(
            "SELECT CASE WHEN json_valid(value) THEN value ->> '$.template' END
             FROM setting WHERE key = 'preferences'",
            [],
            |row| row.get(0),
        )
        .optional()?
        .flatten();
    let template = template.unwrap_or_else(|| DEFAULT_TEMPLATE.into());
    // Without album folders in the template, a folder that holds one album can
    // be meant for all of an artist's. A later scan stores what is safe.
    if !has_album_folders(&template) {
        return Ok(());
    }
    let albums: Vec<i64> = tx
        .prepare(
            "SELECT DISTINCT album_id FROM file JOIN track ON track.id = track_id
             WHERE missing_since IS NULL ORDER BY album_id",
        )?
        .query_map([], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut paths = tx.prepare(
        "SELECT path FROM file JOIN track ON track.id = track_id
         WHERE album_id = ?1 AND missing_since IS NULL",
    )?;
    let mut is_shared = tx.prepare(
        "SELECT EXISTS (
             SELECT 1 FROM file JOIN track ON track.id = track_id
                 JOIN album ON album.id = album_id
             WHERE path >= ?2 || '/' AND path < ?2 || '0' AND missing_since IS NULL
                 AND album.id != ?1
                 AND album.family_id IS NOT (SELECT coalesce(family_id, -1) FROM album
                                             WHERE id = ?1))",
    )?;
    for album in albums {
        let mut rows = paths.query([album])?;
        let mut folder: Option<String> = None;
        let mut is_one = true;
        while let Some(row) = rows.next()? {
            let path: String = row.get(0)?;
            let here = folder_of(&path, &template).map(str::to_owned);
            is_one &= here.is_some() && (folder.is_none() || folder == here);
            folder = folder.or(here);
        }
        let Some(folder) = folder.filter(|_| is_one) else {
            continue;
        };
        if is_shared.query_row(params![album, folder], |row| row.get::<_, bool>(0))? {
            continue;
        }
        tx.execute(
            "INSERT OR IGNORE INTO album_folder (path) VALUES (?1)",
            [&folder],
        )?;
        tx.execute(
            "UPDATE album SET folder_id = (SELECT id FROM album_folder WHERE path = ?2)
             WHERE id = ?1",
            params![album, folder],
        )?;
    }
    Ok(())
}

fn has_album_folders(template: &str) -> bool {
    let parts: Vec<&str> = template.split('/').collect();
    parts[..parts.len().saturating_sub(1)]
        .iter()
        .take_while(|part| !part.contains("{disc}"))
        .any(|part| part.contains("{album}"))
}

/// The album folder that a file lies in. None for the music folder itself.
fn folder_of<'a>(path: &'a str, template: &str) -> Option<&'a str> {
    let folder = path.rsplit_once('/')?.0;
    let parts: Vec<&str> = template.split('/').collect();
    let folders = &parts[..parts.len().saturating_sub(1)];
    if let Some(at) = folders.iter().position(|part| part.contains("{disc}")) {
        let (before, after) = folders[at].split_once("{disc}")?;
        let names: Vec<&str> = folder.split('/').collect();
        let is_disc = names.get(at).is_some_and(|name| {
            name.strip_prefix(before)
                .and_then(|rest| rest.strip_suffix(after))
                .is_some_and(is_number)
        });
        if is_disc {
            let length = names[..at].iter().map(|name| name.len() + 1).sum::<usize>();
            return folder.get(..length.checked_sub(1)?);
        }
    }
    let (above, name) = folder.rsplit_once('/').unwrap_or(("", folder));
    let name = name.to_lowercase();
    let is_disc = ["cd", "disc", "disk"].iter().any(|word| {
        name.strip_prefix(word)
            .is_some_and(|rest| is_number(rest.trim_start_matches([' ', '.', '_', '-'])))
    });
    let folder = if is_disc { above } else { folder };
    (!folder.is_empty()).then_some(folder)
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())
}
