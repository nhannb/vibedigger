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
