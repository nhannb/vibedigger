//! A copy of the database for each of the last days.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::db::{Db, DbError};

const LOOK: Duration = Duration::from_secs(60 * 60);
const KEEP: usize = 7;
const START: &str = "vibedigger-";
const ENDING: &str = ".db";

/// Makes the day's copy at the first look after midnight UTC.
pub async fn back_up_daily(db: Db, data_dir: PathBuf) {
    let folder = data_dir.join("backups");
    let mut every = tokio::time::interval(LOOK);
    loop {
        every.tick().await;
        if let Err(error) = back_up(&db, &folder).await {
            tracing::error!(%error, "could not back up the database");
        }
    }
}

/// Copies the database, unless today's copy is there.
pub async fn back_up(db: &Db, folder: &Path) -> Result<(), DbError> {
    fs::create_dir_all(folder)?;
    let today: String = db
        .read(|c| c.query_row("SELECT date('now')", [], |row| row.get(0)))
        .await?;
    let copy = folder.join(format!("{START}{today}{ENDING}"));
    if copy.exists() {
        return Ok(());
    }
    // A crash leaves this one behind, which SQLite would not write to again.
    let unfinished = folder.join("unfinished");
    match fs::remove_file(&unfinished) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    let to = unfinished.to_string_lossy().into_owned();
    db.read(move |c| c.execute("VACUUM INTO ?1", [to])).await?;
    fs::rename(&unfinished, &copy)?;
    remove_old(folder)?;
    tracing::info!(file = %copy.display(), "backed up the database");
    Ok(())
}

fn remove_old(folder: &Path) -> io::Result<()> {
    let mut copies: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        // Only what this job made, by its date.
        let date = { name.strip_prefix(START) }.and_then(|rest| rest.strip_suffix(ENDING));
        let is_date =
            |date: &str| date.len() == 10 && date.bytes().all(|b| b.is_ascii_digit() || b == b'-');
        if date.is_some_and(is_date) {
            copies.push(path);
        }
    }
    copies.sort();
    let surplus = copies.len().saturating_sub(KEEP);
    copies[..surplus].iter().try_for_each(fs::remove_file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keeps_a_copy_that_opens_for_each_of_seven_days() {
        let root = tempfile::tempdir().unwrap();
        let db = Db::open(&root.path().join("test.db")).unwrap();
        db.write(|tx| tx.execute("INSERT INTO setting VALUES ('a', 'b')", []))
            .await
            .unwrap();
        let folder = root.path().join("backups");
        fs::create_dir(&folder).unwrap();
        for day in 1..=9 {
            fs::write(folder.join(format!("vibedigger-2020-01-0{day}.db")), "").unwrap();
        }
        fs::write(folder.join("vibedigger-before-the-move.db"), "mine").unwrap();
        fs::write(folder.join("unfinished"), "half").unwrap();
        back_up(&db, &folder).await.unwrap();
        back_up(&db, &folder).await.unwrap();

        let mut names: Vec<String> = fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names.len(), 8, "{names:?}");
        assert_eq!(names[0], "vibedigger-2020-01-04.db");
        assert_eq!(names[7], "vibedigger-before-the-move.db");
        let copy = Db::open(&folder.join(&names[6])).unwrap();
        let value: String = copy
            .read(|c| c.query_row("SELECT value FROM setting", [], |row| row.get(0)))
            .await
            .unwrap();
        assert_eq!(value, "b");
    }

    #[test]
    fn copies_made_before_an_upgrade_are_never_removed() {
        let root = tempfile::tempdir().unwrap();
        let kept = root.path().join("before-schema-19-to-21.db");
        fs::write(&kept, "").unwrap();
        for day in 1..=KEEP + 2 {
            fs::write(
                root.path().join(format!("{START}2020-01-{day:02}{ENDING}")),
                "",
            )
            .unwrap();
        }
        remove_old(root.path()).unwrap();
        assert!(kept.exists());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), KEEP + 1);
    }

    #[tokio::test]
    async fn the_days_copy_is_as_private_as_the_database() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("test.db");
        let db = Db::open(&file).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        let folder = root.path().join("backups");
        back_up(&db, &folder).await.unwrap();
        let copy = fs::read_dir(&folder).unwrap().next().unwrap().unwrap();
        assert_eq!(copy.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
}
