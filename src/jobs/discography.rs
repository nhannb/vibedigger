//! Reading an artist's releases from the providers.
//!
//! The first provider that knows the artist is the base. The others only fill
//! its gaps, and only when it is sure that they mean the same artist.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rusqlite::{OptionalExtension, params};
use tokio::sync::Semaphore;
use tokio::time::MissedTickBehavior;

use super::about;
use crate::contracts::{
    ArtistRecord, ArtistRef, Discography, FoundArtist, Outcome, ProviderError, Release,
};
use crate::db::{Db, DbError};
use crate::library::catalogue;
use crate::library::scan::unix_now;
use crate::providers::Providers;
use crate::rules::discography::{Catalogue, name_key};
use crate::rules::editions::family_key;
use crate::rules::text::ratio;

/// A list this young is not read again when the page is opened.
const FRESH: i64 = 12 * 60 * 60;
/// How often the lists of followed artists are read.
const FOLLOWED: i64 = 24 * 60 * 60;
const LOOK_FOR_FOLLOWED: Duration = Duration::from_secs(60 * 60);
/// Artists read at once. Each provider still gets one request at a time.
const AT_ONCE: usize = 3;
/// Song lists read in one go. The rest follow the next time.
const SONG_LISTS: usize = 150;
/// Artists of one name to try before giving up.
const NAMESAKES: usize = 3;

pub struct DiscographyJob {
    db: Db,
    providers: Providers,
    /// The artists being read. True if one was asked for again meanwhile, as
    /// after a corrected match.
    running: Mutex<HashMap<i64, bool>>,
    slots: Semaphore,
}

struct Running {
    job: Arc<DiscographyJob>,
    artist: i64,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.job.lock().remove(&self.artist);
    }
}

struct Artist {
    name: String,
    /// From the tags.
    mbid: Option<String>,
    image_url: Option<String>,
    matches: HashMap<String, Match>,
    /// Pages elsewhere, and genres, from the registry.
    record: ArtistRecord,
    /// The albums here, for telling artists of one name apart.
    albums: HashSet<String>,
    /// Some releases were stored before.
    is_listed: bool,
}

struct Match {
    /// Empty when the user said that this provider does not have the artist.
    id: Option<String>,
    /// `linked`, `name` or `user`, as in the table.
    basis: String,
}

/// What one provider has, once the artist is found there.
struct Found {
    artist_id: String,
    releases: Vec<Release>,
    image_url: Option<String>,
}

impl DiscographyJob {
    pub fn new(db: Db, providers: Providers) -> Arc<Self> {
        Arc::new(Self {
            db,
            providers,
            running: Mutex::default(),
            slots: Semaphore::new(AT_ONCE),
        })
    }

    pub fn providers(&self) -> &Providers {
        &self.providers
    }

    pub fn is_running(&self, artist: i64) -> bool {
        self.lock().contains_key(&artist)
    }

    /// Starts reading in the background, unless the list is still fresh.
    pub async fn start(self: &Arc<Self>, artist: i64, even_if_fresh: bool) -> Result<(), DbError> {
        let checked_at: Option<Option<i64>> = self
            .db
            .read(move |c| {
                let sql = "SELECT releases_checked_at FROM artist WHERE id = ?1";
                c.query_row(sql, [artist], |row| row.get(0)).optional()
            })
            .await?;
        let Some(checked_at) = checked_at else {
            return Ok(());
        };
        let is_fresh = checked_at.is_some_and(|at| at > unix_now() - FRESH);
        if is_fresh && !even_if_fresh {
            return Ok(());
        }
        if !even_if_fresh && self.is_running(artist) {
            return Ok(());
        }
        let Some(running) = self.claim(artist) else {
            return Ok(());
        };
        tokio::spawn(async move { running.job.run(artist).await });
        Ok(())
    }

    /// Reads one artist after another whose list is a day old.
    pub async fn watch_followed(self: Arc<Self>) {
        let mut every = tokio::time::interval(LOOK_FOR_FOLLOWED);
        // Reading many artists can take longer than an hour.
        every.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            every.tick().await;
            let due = self.db.read(|c| {
                c.prepare(
                    "SELECT id FROM artist
                     WHERE followed = 1 AND coalesce(releases_checked_at, 0) < ?1
                     ORDER BY releases_checked_at",
                )?
                .query_map([unix_now() - FOLLOWED], |row| row.get(0))?
                .collect::<rusqlite::Result<Vec<i64>>>()
            });
            for artist in due.await.unwrap_or_default() {
                if !self.is_running(artist)
                    && let Some(running) = self.claim(artist)
                {
                    running.job.run(artist).await;
                }
            }
        }
    }

    fn claim(self: &Arc<Self>, artist: i64) -> Option<Running> {
        match self.lock().entry(artist) {
            Entry::Occupied(mut again) => {
                again.insert(true);
                None
            }
            Entry::Vacant(place) => {
                place.insert(false);
                Some(Running {
                    job: Arc::clone(self),
                    artist,
                })
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<i64, bool>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn run(&self, artist: i64) {
        let _slot = self.slots.acquire().await;
        loop {
            if let Err(error) = self.read_artist(artist).await {
                tracing::error!(artist, %error, "could not store the discography");
            }
            let again = self.lock().insert(artist, false);
            if again != Some(true) {
                return;
            }
        }
    }

    async fn read_artist(&self, id: i64) -> Result<(), DbError> {
        let Some(mut artist) = self.load(id).await? else {
            return Ok(());
        };
        let mut errors = Vec::new();
        self.follow_links(&mut artist, &mut errors).await;

        // A pick of the user says who it is, also to the providers before it.
        let mut picked = HashMap::new();
        let mut known = artist.albums.clone();
        for provider in &self.providers.discographies {
            let own = artist.matches.get(provider.id());
            if !own.is_some_and(|own| own.basis == "user" && own.id.is_some()) {
                continue;
            }
            match find(provider.as_ref(), &artist, &known, true).await {
                Outcome::Results(found) => {
                    known.extend(found.releases.iter().map(album_key));
                    picked.insert(provider.id(), found);
                }
                Outcome::Empty => {}
                Outcome::AccessError(error) => {
                    errors.push(format!("{}: {error}", provider.name()));
                    return self.save_status(id, false, errors).await;
                }
            }
        }
        let name_is_enough = picked.is_empty();

        // An outage stops here. Going on would make another provider the base
        // for a day, and turn the page upside down.
        let mut base = None;
        for provider in &self.providers.discographies {
            let found = match picked.remove(provider.id()) {
                Some(found) => Outcome::Results(found),
                None => find(provider.as_ref(), &artist, &known, name_is_enough).await,
            };
            match found {
                Outcome::Results(found) => {
                    base = Some((provider, found));
                    break;
                }
                Outcome::Empty => {}
                Outcome::AccessError(error) => {
                    errors.push(format!("{}: {error}", provider.name()));
                    return self.save_status(id, false, errors).await;
                }
            }
        }
        let Some((base_provider, base)) = base else {
            // Everybody answered, so what they listed before was wrong.
            self.db
                .write(move |tx| catalogue::store_releases(tx, id, &[], &[]))
                .await?;
            return self.save_status(id, true, errors).await;
        };
        if !artist.is_listed {
            self.show_first(id, &base).await?;
        }
        known.extend(base.releases.iter().map(album_key));
        let mut others: Vec<_> = (self.providers.discographies.iter().enumerate())
            .filter(|(_, provider)| provider.id() != base_provider.id())
            .collect();
        // The one with the links first, as they lead to the rest.
        others.sort_by_key(|(_, provider)| !provider.uses_mbids());
        let place = self.place(base_provider.id());
        let mut found_at = vec![(place, base)];
        let mut silent = Vec::new();
        for (place, provider) in others {
            let found = match picked.remove(provider.id()) {
                Some(found) => Outcome::Results(found),
                None => find(provider.as_ref(), &artist, &known, false).await,
            };
            match found {
                Outcome::Results(found) => {
                    if provider.uses_mbids() && self.mbid(&artist).is_none() {
                        artist.mbid = Some(found.artist_id.clone());
                        self.follow_links(&mut artist, &mut errors).await;
                    }
                    found_at.push((place, found));
                }
                Outcome::Empty => {}
                Outcome::AccessError(error) => {
                    errors.push(format!("{}: {error}", provider.name()));
                    silent.push(provider.id().to_owned());
                }
            }
        }
        // A link can lead to a provider that the name did not. It is then the
        // base, as it will be the next time.
        found_at.sort_by_key(|(place, _)| *place);
        let image_url = self.image(&found_at).await.or(artist.image_url.take());
        let provider_id = |place: usize| self.providers.discographies[place].id();
        let source = provider_id(found_at[0].0);
        let mut ids = Vec::new();
        let mut lists = Vec::new();
        for (place, found) in found_at {
            ids.push((provider_id(place), found.artist_id));
            lists.push(found.releases);
        }
        let mut releases = lists.remove(0);
        let lists: Vec<Catalogue> = lists.into_iter().map(Catalogue::from_releases).collect();
        let gaps = Catalogue::from_releases(releases.iter().cloned()).gaps(&lists);
        releases.extend(gaps.albums);
        releases.extend(gaps.eps);
        releases.extend(gaps.singles);

        let about = ArtistRef {
            name: artist.name.clone(),
            mbid: self.mbid(&artist),
        };
        let record = std::mem::take(&mut artist.record);
        self.db
            .write(move |tx| {
                catalogue::store_releases(tx, id, &releases, &silent)?;
                for (source, found) in artist.matches.iter().filter(|(_, m)| m.basis == "linked") {
                    tx.execute(
                        "INSERT INTO artist_match (artist_id, source, source_id, basis)
                         VALUES (?1, ?2, ?3, 'linked') ON CONFLICT DO UPDATE
                         SET source_id = excluded.source_id, basis = 'linked'
                         WHERE basis != 'user'",
                        params![id, source, found.id],
                    )?;
                }
                for (source, source_id) in &ids {
                    tx.execute(
                        "INSERT INTO artist_match (artist_id, source, source_id, basis)
                         VALUES (?1, ?2, ?3, 'name') ON CONFLICT DO NOTHING",
                        params![id, source, source_id],
                    )?;
                }
                tx.execute(
                    "UPDATE artist SET releases_source = ?2, image_url = ?3,
                         genres = coalesce(?4, genres), aliases = coalesce(?5, aliases)
                     WHERE id = ?1",
                    params![
                        id,
                        source,
                        image_url,
                        catalogue::list_text(&record.genres),
                        catalogue::list_text(&record.aliases)
                    ],
                )
            })
            .await?;
        let links = record.links;
        about::read(&self.db, &self.providers, id, &about, &links, &mut errors).await?;
        self.save_status(id, true, errors).await?;
        self.read_songs(id).await
    }

    /// Stores what the base has at once, so that a new artist's page need not
    /// wait for the slower providers.
    async fn show_first(&self, id: i64, base: &Found) -> Result<(), DbError> {
        let (releases, image_url) = (base.releases.clone(), base.image_url.clone());
        self.db
            .write(move |tx| {
                catalogue::store_releases(tx, id, &releases, &[])?;
                tx.execute(
                    "UPDATE artist SET image_url = coalesce(?2, image_url) WHERE id = ?1",
                    params![id, image_url],
                )
            })
            .await?;
        Ok(())
    }

    fn place(&self, provider: &str) -> usize {
        let mut providers = self.providers.discographies.iter();
        providers.position(|p| p.id() == provider).unwrap_or(0)
    }

    /// The first picture that a provider has of the artist.
    async fn image(&self, found_at: &[(usize, Found)]) -> Option<String> {
        for (place, found) in found_at {
            if found.image_url.is_some() {
                return found.image_url.clone();
            }
            let provider = &self.providers.discographies[*place];
            if let Outcome::Results(details) = provider.artist(&found.artist_id).await
                && details.image_url.is_some()
            {
                return details.image_url;
            }
        }
        None
    }

    async fn save_status(&self, id: i64, done: bool, errors: Vec<String>) -> Result<(), DbError> {
        let error = (!errors.is_empty()).then(|| errors.join(". "));
        self.db
            .write(move |tx| {
                tx.execute(
                    "UPDATE artist SET releases_error = ?2,
                         releases_checked_at = iif(?3, ?4, releases_checked_at)
                     WHERE id = ?1",
                    params![id, error, done, unix_now()],
                )
            })
            .await?;
        Ok(())
    }

    async fn load(&self, id: i64) -> Result<Option<Artist>, DbError> {
        self.db
            .read(move |c| {
                let artist = c
                    .query_row(
                        "SELECT name, mbid, image_url FROM artist WHERE id = ?1",
                        [id],
                        |row| {
                            Ok(Artist {
                                name: row.get(0)?,
                                mbid: row.get(1)?,
                                image_url: row.get(2)?,
                                matches: HashMap::new(),
                                record: ArtistRecord::default(),
                                albums: HashSet::new(),
                                is_listed: false,
                            })
                        },
                    )
                    .optional()?;
                let Some(mut artist) = artist else {
                    return Ok(None);
                };
                artist.matches = c
                    .prepare(
                        "SELECT source, source_id, basis FROM artist_match WHERE artist_id = ?1",
                    )?
                    .query_map([id], |row| {
                        let (id, basis) = (row.get(1)?, row.get(2)?);
                        Ok((row.get(0)?, Match { id, basis }))
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                let rows = catalogue::albums(c, id)?;
                artist.is_listed = rows.iter().any(|row| !row.release.source.is_empty());
                artist.albums = rows
                    .iter()
                    .filter(|row| row.has_files)
                    .map(|row| album_key(&row.release))
                    .collect();
                Ok(Some(artist))
            })
            .await
    }

    /// The artist's MusicBrainz id. A match that was found or picked here wins
    /// over the tags.
    fn mbid(&self, artist: &Artist) -> Option<String> {
        let mut providers = self.providers.discographies.iter();
        let provider = providers.find(|provider| provider.uses_mbids());
        match provider.and_then(|provider| artist.matches.get(provider.id())) {
            Some(found) => found.id.clone(),
            None => artist.mbid.clone(),
        }
    }

    /// Finds the artist at other providers through the links that people keep
    /// for a MusicBrainz id.
    async fn follow_links(&self, artist: &mut Artist, errors: &mut Vec<String>) {
        let Some(mbid) = self.mbid(artist) else {
            return;
        };
        let record = match self.providers.registry.look_up(&mbid).await {
            Outcome::Results(record) => record,
            Outcome::Empty => return,
            Outcome::AccessError(error) => {
                errors.push(format!("Links to other services: {error}"));
                return;
            }
        };
        for provider in &self.providers.discographies {
            let mut ids = (record.links.iter()).filter_map(|url| provider.artist_id_in(url));
            let is_picked = (artist.matches.get(provider.id())).is_some_and(|m| m.basis == "user");
            if let Some(id) = ids.next()
                && !is_picked
            {
                let (id, basis) = (Some(id), "linked".to_owned());
                let found = Match { id, basis };
                artist.matches.insert(provider.id().to_owned(), found);
            }
        }
        artist.record = record;
    }

    /// Reads song lists: first where the size of an edition decides which one
    /// to complete, then of the editions to complete.
    ///
    /// The provider with the MusicBrainz ids needs two seconds for each list.
    /// The second kind of list is therefore only read there for albums in the
    /// folder. The rest are read when they are opened.
    async fn read_songs(&self, artist: i64) -> Result<(), DbError> {
        let is_slow = |source: &str| {
            let mut providers = self.providers.discographies.iter();
            providers.any(|provider| provider.id() == source && provider.uses_mbids())
        };
        let mut left = SONG_LISTS;
        let mut silent = HashSet::new();
        for only_sizes in [true, false] {
            let rows = self.db.read(move |c| catalogue::albums(c, artist)).await?;
            let mut editions: HashMap<Option<i64>, usize> = HashMap::new();
            for row in &rows {
                *editions.entry(row.family).or_default() += 1;
            }
            let wanted = rows.iter().filter(|row| {
                let needed = if only_sizes {
                    row.release.tracks.is_none() && editions[&row.family] > 1
                } else {
                    // So are live albums and the like.
                    let is_wanted = row.is_target && row.release.also.is_empty();
                    row.has_files || (is_wanted && !is_slow(&row.release.source))
                };
                needed && !row.songs_checked && !row.release.source.is_empty()
            });
            for row in wanted {
                if left == 0 || silent.contains(&row.release.source) {
                    continue;
                }
                left -= 1;
                if self.read_song_list(row.id, &row.release).await?.is_err() {
                    silent.insert(row.release.source.clone());
                }
            }
            self.db
                .write(move |tx| {
                    catalogue::link_songs(tx, artist)?;
                    catalogue::choose_targets(tx, artist)
                })
                .await?;
        }
        Ok(())
    }

    /// Reads and stores the songs of one release.
    async fn read_song_list(
        &self,
        album: i64,
        release: &Release,
    ) -> Result<Result<(), ProviderError>, DbError> {
        let mut providers = self.providers.discographies.iter();
        let Some(provider) = providers.find(|provider| provider.id() == release.source) else {
            return Ok(Ok(()));
        };
        let songs = match provider.songs(&release.id).await {
            Outcome::Results(songs) => songs,
            Outcome::Empty => Vec::new(),
            Outcome::AccessError(error) => {
                tracing::warn!(album, provider = provider.id(), %error, "no song list");
                return Ok(Err(error));
            }
        };
        self.db
            .write(move |tx| catalogue::store_songs(tx, album, &songs))
            .await?;
        Ok(Ok(()))
    }

    /// Reads the songs of a release that the user opened, if they are not
    /// known yet.
    pub async fn open_album(&self, album: i64) -> Result<Result<(), ProviderError>, DbError> {
        let found = self.db.read(move |c| {
            let sql = "SELECT artist_id FROM album
                       WHERE id = ?1 AND source IS NOT NULL AND songs_checked_at IS NULL";
            let artist: Option<i64> = c.query_row(sql, [album], |row| row.get(0)).optional()?;
            let Some(artist) = artist else {
                return Ok(None);
            };
            let rows = catalogue::albums(c, artist)?;
            let row = rows.into_iter().find(|row| row.id == album);
            Ok(row.map(|row| (artist, row.release)))
        });
        let Some((artist, release)) = found.await? else {
            return Ok(Ok(()));
        };
        let answer = self.read_song_list(album, &release).await?;
        if answer.is_ok() {
            self.db
                .write(move |tx| {
                    catalogue::link_songs(tx, artist)?;
                    catalogue::choose_targets(tx, artist)
                })
                .await?;
        }
        Ok(answer)
    }
}

/// Finds the artist at one provider, and what they released there.
///
/// Artists share names. So a match by name needs an album in common with
/// `known`, unless `name_is_enough` and nobody of that name has one.
async fn find(
    provider: &dyn Discography,
    artist: &Artist,
    known: &HashSet<String>,
    name_is_enough: bool,
) -> Outcome<Found> {
    if let Some(found) = artist.matches.get(provider.id()) {
        let Some(id) = &found.id else {
            return Outcome::Empty;
        };
        match provider.releases(id).await {
            Outcome::Results(releases) => {
                return Outcome::Results(Found {
                    artist_id: id.clone(),
                    releases,
                    image_url: None,
                });
            }
            // An id can be retired. The user's own pick stands even then.
            Outcome::Empty if found.basis != "user" => {}
            Outcome::Empty => return Outcome::Empty,
            Outcome::AccessError(error) => return Outcome::AccessError(error),
        }
    }
    let namesakes = match provider.search_artists(&artist.name).await {
        Outcome::Results(artists) => by_likeness(artists, &artist.name),
        Outcome::Empty => return Outcome::Empty,
        Outcome::AccessError(error) => return Outcome::AccessError(error),
    };
    let own_name = name_key(&artist.name);
    let mut first = None;
    for one in namesakes.into_iter().take(NAMESAKES) {
        let releases = match provider.releases(&one.id).await {
            Outcome::Results(releases) => releases,
            Outcome::Empty => continue,
            Outcome::AccessError(error) => return Outcome::AccessError(error),
        };
        let has_known = releases.iter().map(album_key).any(|title| {
            // Everybody has a "Greatest Hits".
            let says_little = title == own_name || COMMON_TITLES.contains(&title.as_str());
            !says_little && known.contains(&title)
        });
        let is_exact = name_key(&one.name) == own_name;
        let found = Found {
            artist_id: one.id,
            releases,
            image_url: one.image_url,
        };
        if has_known {
            return Outcome::Results(found);
        }
        if first.is_none() && is_exact {
            first = Some(found);
        }
    }
    match first {
        Some(found) if name_is_enough => Outcome::Results(found),
        _ => Outcome::Empty,
    }
}

const COMMON_TITLES: [&str; 7] = [
    "greatest hits",
    "the greatest hits",
    "best of",
    "the best of",
    "live",
    "singles",
    "christmas",
];

/// The artists that may be meant: those of the same name, the largest first,
/// and then the ones with nearly the same name.
fn by_likeness(artists: Vec<FoundArtist>, name: &str) -> Vec<FoundArtist> {
    let own = name_key(name);
    let mut likely: Vec<(bool, FoundArtist)> = artists
        .into_iter()
        .map(|artist| (name_key(&artist.name), artist))
        .filter(|(key, _)| ratio(&own, key) >= 0.85)
        .map(|(key, artist)| (key != own, artist))
        .collect();
    likely.sort_by_key(|(differs, artist)| (*differs, std::cmp::Reverse(artist.weight)));
    likely.into_iter().map(|(_, artist)| artist).collect()
}

fn album_key(release: &Release) -> String {
    name_key(&family_key(&release.title))
}
