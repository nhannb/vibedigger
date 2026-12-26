//! Telling the media server what changed.
#![allow(clippy::unwrap_used)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use vibedigger::contracts::{Answer, LibraryPath, MediaServer, Provider, ProviderError};
use vibedigger::db::Db;
use vibedigger::jobs::NoticeJob;
use vibedigger::library::moves::note_change;

#[derive(Default)]
struct Player {
    is_off: AtomicBool,
    heard: Mutex<Vec<String>>,
}

impl Provider for Player {
    fn id(&self) -> &'static str {
        "player"
    }

    fn name(&self) -> &'static str {
        "player"
    }
}

impl MediaServer for Player {
    fn check(&self) -> Answer<'_, Result<(), ProviderError>> {
        Box::pin(async { Ok(()) })
    }

    fn folders_changed<'a>(
        &'a self,
        folders: &'a [LibraryPath],
    ) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            if self.is_off.load(Ordering::Relaxed) {
                return Err(ProviderError::Unreachable("switched off".into()));
            }
            let mut heard = self.heard.lock().unwrap();
            heard.extend(folders.iter().map(ToString::to_string));
            Ok(())
        })
    }
}

#[tokio::test]
async fn folders_wait_until_the_server_is_back_and_are_told_once() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("test.db")).unwrap();
    let player = Arc::new(Player::default());
    let job = NoticeJob::new(db.clone(), Some(player.clone()));
    db.write(|tx| {
        for file in ["Air/Moon Safari/1.flac", "Air/Moon Safari/2.flac", "x.mp3"] {
            note_change(tx, &LibraryPath::new(file).unwrap(), 1)?;
        }
        Ok(())
    })
    .await
    .unwrap();

    player.is_off.store(true, Ordering::Relaxed);
    assert!(!job.send().await.unwrap());
    player.is_off.store(false, Ordering::Relaxed);
    assert!(job.send().await.unwrap());
    assert!(job.send().await.unwrap());
    // The second one is the music folder itself.
    assert_eq!(*player.heard.lock().unwrap(), ["", "Air/Moon Safari"]);
}

#[tokio::test]
async fn a_later_track_postpones_only_its_own_folder_across_restart() {
    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("test.db")).unwrap();
    let player = Arc::new(Player::default());
    let now = vibedigger::library::scan::unix_now();
    db.write(move |tx| {
        for (file, age) in [("A/1.flac", 300), ("B/1.flac", 181), ("A/2.flac", 60)] {
            note_change(tx, &LibraryPath::new(file).unwrap(), now - age)?;
        }
        Ok(())
    })
    .await
    .unwrap();
    let job = NoticeJob::new(db.clone(), Some(player.clone()));
    assert!(job.send().await.unwrap());
    assert_eq!(*player.heard.lock().unwrap(), ["B"]);
    db.write(|tx| {
        assert_eq!(
            tx.execute(
                "UPDATE changed_folder SET changed_at = changed_at - 180 WHERE path = 'A'",
                []
            )?,
            1
        );
        Ok(())
    })
    .await
    .unwrap();
    let restarted = NoticeJob::new(db, Some(player.clone()));
    assert!(restarted.send().await.unwrap());
    assert!(restarted.send().await.unwrap());
    assert_eq!(*player.heard.lock().unwrap(), ["B", "A"]);
}

#[tokio::test]
async fn playlist_sync_is_opt_in_and_retries_after_edits_and_scans() {
    use vibedigger::jobs::playlists::send;
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("test.db")).unwrap();
    let server = Player::default();
    db.write(|tx| {
        tx.execute_batch(
            "INSERT INTO playlist(name) VALUES('Local');
 INSERT INTO job_run(job,started_at) VALUES('scan',1);",
        )
    })
    .await
    .unwrap();
    assert!(!send(&db, &server).await.unwrap());
    db.write(|tx| tx.execute("UPDATE playlist SET sync=1", []))
        .await
        .unwrap();
    assert!(send(&db, &server).await.unwrap());
    assert!(!send(&db, &server).await.unwrap());
    db.write(|tx| tx.execute("UPDATE playlist SET name='Edited'", []))
        .await
        .unwrap();
    assert!(send(&db, &server).await.unwrap());
    db.write(|tx| tx.execute("UPDATE job_run SET finished_at=2", []))
        .await
        .unwrap();
    assert!(send(&db, &server).await.unwrap());
    db.write(|tx| tx.execute("UPDATE playlist SET sync=0", []))
        .await
        .unwrap();
    assert!(!send(&db, &server).await.unwrap());
}
