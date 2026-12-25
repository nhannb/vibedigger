//! Finding an artist or an album that need not be here yet.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Query, State};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::artist::{forget_matches, provider};
use super::{App, Failure};
use crate::contracts::{Discography, FoundAlbum, FoundArtist, Outcome};
use crate::library::catalogue;
use crate::library::people::{self, SameName, There};
use crate::rules::discography::name_key;

#[derive(Deserialize)]
pub struct Search {
    text: String,
    /// The provider to ask. Without one, the first that finds something.
    source: Option<String>,
}

#[derive(Serialize)]
pub struct Found {
    /// Who answered. Empty when nobody knows it.
    source: Option<Named>,
    /// Who can be asked too.
    others: Vec<Named>,
    artists: Vec<ArtistHit>,
    albums: Vec<AlbumHit>,
    /// The providers that did not answer, and why.
    trouble: Vec<String>,
}

#[derive(Serialize)]
pub(super) struct Named {
    id: &'static str,
    name: &'static str,
}

#[derive(Serialize)]
struct ArtistHit {
    #[serde(flatten)]
    artist: FoundArtist,
    page_url: String,
    /// The artist here, if it is surely the same.
    known: Option<i64>,
}

#[derive(Serialize)]
struct AlbumHit {
    #[serde(flatten)]
    album: FoundAlbum,
    known: Option<i64>,
}

/// Asks one provider after another until one finds something. The first is
/// the fastest. The last allows one request a second and is often busy, so it
/// is only asked when nobody else knows the name, or by hand.
pub async fn search(
    State(app): State<App>,
    Query(query): Query<Search>,
) -> Result<Json<Found>, Failure> {
    let all = &app.discography.providers().discographies;
    let text = query.text.trim();
    let mut found = Found {
        source: None,
        others: Vec::new(),
        artists: Vec::new(),
        albums: Vec::new(),
        trouble: Vec::new(),
    };
    let asked: Vec<Arc<dyn Discography>> = match &query.source {
        Some(source) => vec![provider(&app, source)?],
        None => all.clone(),
    };
    for provider in asked {
        if text.is_empty() {
            break;
        }
        let (artists, albums) = tokio::join!(
            provider.search_artists(text),
            provider.search_albums(text, None)
        );
        let mut trouble = None;
        let mut list = |error| trouble = Some(format!("{}: {error}", provider.name()));
        let artists = items(artists, &mut list);
        let albums = items(albums, &mut list);
        found.trouble.extend(trouble);
        if artists.is_empty() && albums.is_empty() {
            continue;
        }
        found.source = Some(named(provider.as_ref()));
        (found.artists, found.albums) = here(&app, provider, text, artists, albums).await?;
        break;
    }
    let source = found.source.as_ref().map(|source| source.id);
    let others = all.iter().filter(|provider| Some(provider.id()) != source);
    found.others = others.map(|provider| named(provider.as_ref())).collect();
    Ok(Json(found))
}

pub(super) fn named(provider: &dyn Discography) -> Named {
    Named {
        id: provider.id(),
        name: provider.name(),
    }
}

fn items<T>(
    answer: Outcome<Vec<T>>,
    trouble: &mut impl FnMut(crate::contracts::ProviderError),
) -> Vec<T> {
    match answer {
        Outcome::Results(items) => items,
        Outcome::Empty => Vec::new(),
        Outcome::AccessError(error) => {
            trouble(error);
            Vec::new()
        }
    }
}

/// Adds which of them are here already, and puts the exact names first.
async fn here(
    app: &App,
    provider: Arc<dyn Discography>,
    text: &str,
    mut artists: Vec<FoundArtist>,
    albums: Vec<FoundAlbum>,
) -> Result<(Vec<ArtistHit>, Vec<AlbumHit>), Failure> {
    let wanted = name_key(text);
    artists.sort_by_key(|artist| name_key(&artist.name) != wanted);
    let hits = app.db.read(move |c| {
        let artists = artists.into_iter().map(|artist| {
            Ok(ArtistHit {
                page_url: provider.artist_page(&artist.id),
                known: people::known(c, &there(provider.as_ref(), &artist.id, &artist.name))?,
                artist,
            })
        });
        let artists = artists.collect::<rusqlite::Result<_>>()?;
        let albums = albums.into_iter().map(|album| {
            let who = there(provider.as_ref(), &album.artist_id, &album.artist);
            Ok(AlbumHit {
                known: known_album(c, &who, &album)?,
                album,
            })
        });
        Ok((artists, albums.collect::<rusqlite::Result<_>>()?))
    });
    Ok(hits.await?)
}

fn there(provider: &dyn Discography, id: &str, name: &str) -> There {
    There {
        source: provider.id().to_owned(),
        id: id.to_owned(),
        name: name.to_owned(),
        is_mbid: provider.uses_mbids(),
    }
}

fn known_album(
    c: &Connection,
    artist: &There,
    album: &FoundAlbum,
) -> rusqlite::Result<Option<i64>> {
    match people::known(c, artist)? {
        Some(artist) => catalogue::find_release(c, artist, &album.release),
        None => Ok(None),
    }
}

#[derive(Deserialize)]
pub struct Open {
    source: String,
    /// The artist to open, or the album.
    artist_id: Option<String>,
    album_id: Option<String>,
    /// What the user said about artists here with the same name: it is this
    /// one, or none of them.
    same_as: Option<i64>,
    #[serde(default)]
    is_new: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Opened {
    Artist(i64),
    Album(i64),
    /// The user has to say whether it is one of these.
    Ask {
        name: String,
        artists: Vec<SameName>,
    },
}

/// Gives what was found a page here. Nothing is followed or fetched yet.
pub async fn open(State(app): State<App>, Json(open): Json<Open>) -> Result<Json<Opened>, Failure> {
    let provider = provider(&app, &open.source)?;
    let (who, release) = match (&open.album_id, &open.artist_id) {
        (Some(id), _) => {
            let album = result(provider.release(id).await)?;
            let who = there(provider.as_ref(), &album.artist_id, &album.artist);
            (who, Some(album.release))
        }
        (None, Some(id)) => {
            let artist = result(provider.artist(id).await)?;
            (there(provider.as_ref(), &artist.id, &artist.name), None)
        }
        (None, None) => return Err(Failure::NotFound),
    };
    let asked = who.clone();
    let (known, namesakes) = app
        .db
        .read(move |c| Ok((people::known(c, &asked)?, people::same_name(c, &asked)?)))
        .await?;
    let is_here = |id: i64| namesakes.iter().any(|one| one.id == id);
    let artist = match (known, open.same_as) {
        (Some(id), _) => id,
        (None, Some(id)) if is_here(id) => {
            // What was found by name alone may have been somebody else.
            forget_matches(&app, id).await?;
            let who = who.clone();
            app.db.write(move |tx| people::pick(tx, id, &who)).await?;
            id
        }
        (None, Some(_)) => return Err(Failure::NotFound),
        (None, None) if !namesakes.is_empty() && !open.is_new => {
            return Ok(Json(Opened::Ask {
                name: who.name,
                artists: namesakes,
            }));
        }
        (None, None) => app.db.write(move |tx| people::add(tx, &who)).await?,
    };
    let Some(release) = release else {
        return Ok(Json(Opened::Artist(artist)));
    };
    let add = app
        .db
        .write(move |tx| catalogue::add_release(tx, artist, &release));
    Ok(Json(Opened::Album(add.await?)))
}

fn result<T>(answer: Outcome<T>) -> Result<T, Failure> {
    match answer {
        Outcome::Results(found) => Ok(found),
        Outcome::Empty => Err(Failure::NotFound),
        Outcome::AccessError(error) => Err(Failure::Provider(error)),
    }
}
