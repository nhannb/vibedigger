//! An artist's biography and similar artists.

use rusqlite::params;

use crate::contracts::{ArtistRef, Outcome};
use crate::db::{Db, DbError};
use crate::library::scan::unix_now;
use crate::providers::Providers;
use crate::rules::discography::name_key;

/// Both change slowly.
const FRESH: i64 = 30 * 24 * 60 * 60;
/// Kept for each artist. The page shows the first, and discovery uses all.
const SIMILAR: usize = 100;

/// Reads both, unless that was done this month. What a provider did not answer
/// stays as it is, goes to `errors`, and is asked for again the next time.
pub async fn read(
    db: &Db,
    providers: &Providers,
    id: i64,
    artist: &ArtistRef,
    links: &[String],
    errors: &mut Vec<String>,
) -> Result<(), DbError> {
    let Some(mbid) = &artist.mbid else {
        return Ok(());
    };
    let is_fresh = db.read(move |c| {
        let sql = "SELECT coalesce(about_checked_at > ?2, 0) FROM artist WHERE id = ?1";
        c.query_row(sql, [id, unix_now() - FRESH], |row| row.get(0))
    });
    if is_fresh.await? {
        return Ok(());
    }
    let known_errors = errors.len();

    let mut about = None;
    for provider in &providers.biographers {
        match provider.about(mbid, links).await {
            Outcome::Results(found) => {
                about = Some((found, provider.name()));
                break;
            }
            Outcome::Empty => {}
            Outcome::AccessError(error) => {
                errors.push(format!("Biography from {}: {error}", provider.name()));
            }
        }
    }
    let similar = match providers.similar.similar_to(artist, SIMILAR).await {
        Outcome::Results(similar) => Some(similar),
        Outcome::Empty => Some(Vec::new()),
        Outcome::AccessError(error) => {
            let name = providers.similar.name();
            errors.push(format!("Similar artists from {name}: {error}"));
            None
        }
    };

    let is_done = errors.len() == known_errors;
    db.write(move |tx| {
        if about.is_some() || is_done {
            let (about, source) = about.unzip();
            let (text, url) = about.map(|found| (found.text, found.url)).unzip();
            tx.execute(
                "UPDATE artist SET about = ?2, about_url = ?3, about_source = ?4 WHERE id = ?1",
                params![id, text, url, source],
            )?;
        }
        if let Some(similar) = similar {
            tx.execute("DELETE FROM similar_artist WHERE artist_id = ?1", [id])?;
            let mut insert = tx.prepare_cached(
                "INSERT INTO similar_artist (artist_id, place, name, name_key, mbid, score)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            )?;
            for (place, one) in (0_i64..).zip(&similar) {
                let key = name_key(&one.name);
                insert.execute(params![id, place, one.name, key, one.mbid, one.score])?;
            }
        }
        if is_done {
            tx.execute(
                "UPDATE artist SET about_checked_at = ?2 WHERE id = ?1",
                [id, unix_now()],
            )?;
        }
        Ok(())
    })
    .await
}
