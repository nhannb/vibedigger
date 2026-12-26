//! Publish one snapshot at a time. Never hold a connection during network I/O.
use crate::{
    contracts::{LibraryPath, MediaServer, Playlist, Published},
    db::{Db, DbError},
    library::scan::unix_now,
};
use rusqlite::{OptionalExtension, params};
use std::{sync::Arc, time::Duration};

pub async fn run(db: Db, server: Arc<dyn MediaServer>) {
    loop {
        match send(&db, server.as_ref()).await {
            Ok(true) => continue,
            Err(error) => tracing::warn!(%error,"playlist sync failed"),
            Ok(false) => {}
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

pub async fn send(db: &Db, server: &dyn MediaServer) -> Result<bool, DbError> {
    let now = unix_now();
    let next = db.read(move |c| snapshot(c, now)).await?;
    let Some((id, revision, list, missing)) = next else {
        return Ok(false);
    };
    let result = if missing > 0 {
        Err(format!(
            "{missing} unavailable locally. The server copy is unchanged."
        ))
    } else if list.paths.is_empty() && list.remote.is_none() {
        Err("Add a track to start syncing.".into())
    } else {
        server.publish(&list).await.map_err(|e| e.to_string())
    };
    db.write(move |tx| record(tx, id, revision, result)).await?;
    Ok(true)
}
type Snapshot = (i64, i64, Playlist, usize);
fn snapshot(c: &rusqlite::Connection, now: i64) -> rusqlite::Result<Option<Snapshot>> {
    let sql = "SELECT id,revision,name,remote FROM playlist WHERE sync AND sync_after<=?1 ORDER BY sync_after,id LIMIT 1";
    let row = c
        .query_row(sql, [now], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i64>(1)?,
                r.get(2)?,
                r.get(3)?,
            ))
        })
        .optional()?;
    let Some((id, revision, name, remote)) = row else {
        return Ok(None);
    };
    let mut files=c.prepare_cached("SELECT (SELECT path FROM file WHERE track_id=s.track_id AND missing_since IS NULL AND read_error IS NULL ORDER BY id LIMIT 1) FROM playlist_song s WHERE playlist_id=?1 ORDER BY position")?;
    let mut paths = Vec::new();
    let mut missing = 0;
    for item in files.query_map([id], |row| row.get::<_, Option<String>>(0))? {
        if let Some(path) = item?.and_then(|p| LibraryPath::new(p).ok()) {
            paths.push(path)
        } else {
            missing += 1
        }
    }
    Ok(Some((
        id,
        revision,
        Playlist {
            name,
            remote,
            paths,
        },
        missing,
    )))
}
fn record(
    tx: &rusqlite::Transaction<'_>,
    id: i64,
    revision: i64,
    result: Result<Published, String>,
) -> rusqlite::Result<()> {
    let now = unix_now();
    match result {
        Ok(Published::Created(remote)) => {
            // Even a concurrent edit must retain ownership of the playlist just created.
            tx.execute(
                "UPDATE playlist SET remote=?2,sync_after=0 WHERE id=?1 AND remote IS NULL",
                params![id, remote],
            )?;
        }
        Ok(Published::Synced) => {
            tx.execute("UPDATE playlist SET synced_at=?3,sync_after=?3+3600,sync_error=NULL WHERE id=?1 AND revision=?2 AND sync",[id,revision,now])?;
        }
        Err(error) => {
            tx.execute("UPDATE playlist SET sync_error=?3,sync_after=?4 WHERE id=?1 AND revision=?2 AND sync",params![id,revision,error,now+120])?;
        }
    }
    Ok(())
}
