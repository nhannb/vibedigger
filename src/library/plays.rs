//! What the user likes, judged by what the library holds. For users who keep
//! no listening history.

use crate::contracts::ProviderError;
use crate::contracts::{Answer, ListeningHistory, Outcome, Period, PlayedArtist, Provider};
use crate::db::Db;

pub struct OwnedSongs {
    db: Db,
}

impl OwnedSongs {
    pub fn new(db: Db) -> Self {
        Self { db }
    }
}

impl Provider for OwnedSongs {
    fn id(&self) -> &'static str {
        "owned"
    }

    fn name(&self) -> &'static str {
        "your library"
    }
}

impl ListeningHistory for OwnedSongs {
    /// Each song counts as one play. There is nothing to say about a month.
    fn top_artists(&self, period: Period, limit: usize) -> Answer<'_, Outcome<Vec<PlayedArtist>>> {
        Box::pin(async move {
            if period != Period::AllTime {
                return Outcome::Empty;
            }
            let artists = self.db.read(move |c| {
                c.prepare(
                    "SELECT artist.name, artist.mbid, count(DISTINCT track.id) AS songs
                     FROM artist JOIN album ON artist_id = artist.id
                     JOIN track ON album_id = album.id JOIN file ON file.track_id = track.id
                     WHERE missing_since IS NULL AND name_key NOT IN
                         ('various artists', 'various', 'va', 'unknown artist')
                     GROUP BY artist.id ORDER BY songs DESC, name_key LIMIT ?1",
                )?
                .query_map([limit], |row| {
                    Ok(PlayedArtist {
                        name: row.get(0)?,
                        mbid: row.get(1)?,
                        plays: row.get(2)?,
                    })
                })?
                .collect()
            });
            let answer = artists.await.map(Some);
            Outcome::list(answer.map_err(|error| ProviderError::BadResponse(error.to_string())))
        })
    }
}
