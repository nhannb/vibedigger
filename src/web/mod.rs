//! The JSON API, and the page files built into the program.

use std::sync::Arc;

use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use rust_embed::RustEmbed;
use serde::Serialize;

use crate::config::Secret;
use crate::connections::Connections;
use crate::contracts::ProviderError;
use crate::db::{Db, DbError};
use crate::jobs::{
    DiscographyJob, DiscoveryJob, DownloadJob, ImportJob, Refused, ScanJob, TidyJob,
};
use crate::{APP_NAME, APP_VERSION};

mod album;
mod artist;
mod connections;
mod covers;
mod discovery;
mod downloads;
mod imports;
mod library;
mod login;
mod playlists;
mod preferences;
mod search;
mod tidy;

pub use covers::Covers;

#[derive(RustEmbed)]
#[folder = "web/dist/"]
// So that Rust work does not need Node. The page then says what to do.
#[allow_missing = true]
struct PageFiles;

#[derive(Clone)]
pub struct App {
    pub db: Db,
    pub scan: Arc<ScanJob>,
    pub discography: Arc<DiscographyJob>,
    pub discovery: Arc<DiscoveryJob>,
    pub downloads: Arc<DownloadJob>,
    pub imports: Arc<ImportJob>,
    pub tidy: Arc<TidyJob>,
    pub connections: Arc<Connections>,
    pub covers: Arc<Covers>,
    /// Without one, everybody may use the app.
    pub password: Option<Secret>,
}

pub fn router(app: App) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route(
            "/api/session",
            get(login::status)
                .post(login::sign_in)
                .delete(login::sign_out),
        )
        .route("/api/library", get(library::overview))
        .route("/api/artists", get(library::artists))
        .route("/api/artists", post(artist::add))
        .route("/api/artists/{id}", get(artist::page))
        .route("/api/artists/{id}/releases", post(artist::read_releases))
        .route("/api/artists/{id}/followed", put(artist::follow))
        .route("/api/artists/{id}/candidates", get(artist::candidates))
        .route(
            "/api/artists/{id}/matches/{source}",
            put(artist::pick_match),
        )
        .route(
            "/api/artists/{id}/matches/{source}",
            delete(artist::undo_match),
        )
        .route("/api/search", get(search::search))
        .route("/api/search/open", post(search::open))
        .route(
            "/api/playlists",
            get(playlists::list).post(playlists::create),
        )
        .route(
            "/api/playlists/{id}",
            get(playlists::songs)
                .put(playlists::change)
                .delete(playlists::remove),
        )
        .route("/api/tracks", get(library::tracks))
        .route("/api/albums", get(library::albums))
        .route("/api/albums/{id}", get(album::page))
        .route("/api/albums/{id}/cover", get(album::folder_cover))
        .route("/api/albums/{id}/songs", post(album::read_songs))
        .route("/api/albums/{id}/target", put(album::lock_edition))
        .route("/api/albums/{id}/target", delete(album::unlock_edition))
        .route("/api/albums/{id}/complete", post(downloads::complete_album))
        .route("/api/albums/{id}/torrents", get(downloads::torrents))
        .route("/api/albums/{id}/torrents", post(downloads::pick_torrent))
        .route("/api/tracks/{id}/clip", get(album::clip))
        .route("/api/tracks/{id}/search", post(downloads::search))
        .route("/api/tracks/{id}/want", post(downloads::want))
        .route("/api/downloads", get(downloads::list))
        .route("/api/downloads/{id}", get(downloads::one))
        .route("/api/downloads/{id}", delete(downloads::cancel))
        .route("/api/downloads/{id}/pick", post(downloads::pick))
        .route("/api/quarantine/{id}/audio", get(album::review_audio))
        .route("/api/quarantine", get(downloads::quarantined))
        .route(
            "/api/quarantine/{id}",
            delete(downloads::delete_quarantined),
        )
        .route(
            "/api/quarantine/{id}/import",
            post(downloads::import_anyway),
        )
        .route("/api/imports", get(imports::list))
        .route("/api/imports/look", post(imports::look))
        .route("/api/imports/{id}", get(imports::one))
        .route("/api/imports/{id}/release", put(imports::choose))
        .route("/api/imports/{id}/artist", put(imports::set_artist))
        .route("/api/imports/{id}/files/{file}", put(imports::set_song))
        .route("/api/imports/{id}/start", post(imports::start))
        .route("/api/recycled", get(downloads::recycled))
        .route("/api/recycled/{id}", delete(downloads::delete_recycled))
        .route("/api/recycled/{id}/restore", post(downloads::restore))
        .route("/api/preferences", get(preferences::read))
        .route("/api/preferences", put(preferences::save))
        .route("/api/connections", get(connections::read))
        .route("/api/connections/{service}", put(connections::save))
        .route("/api/connections/{service}", delete(connections::reset))
        .route("/api/cover", get(covers::cover))
        .route("/api/discovery", get(discovery::page))
        .route("/api/discovery/refresh", post(discovery::refresh))
        .route("/api/tidy", get(tidy::plans))
        .route("/api/upgrade-notice", get(tidy::notice))
        .route("/api/upgrade-notice", delete(tidy::close_notice))
        .route("/api/lyrics", get(tidy::lyrics))
        .route("/api/history", get(tidy::history))
        .route("/api/tidy/{task}", post(tidy::make))
        .route("/api/plans/{id}", get(tidy::changes))
        .route("/api/plans/{id}/chosen", put(tidy::choose))
        .route("/api/plans/{id}/apply", post(tidy::apply))
        .route("/api/plans/{id}/undo", post(tidy::undo))
        .route("/api/files/{id}/audio", get(album::audio))
        .route("/api/files/{id}/replace", post(downloads::replace))
        .route("/api/files/{id}", delete(downloads::delete_file))
        .route("/api/files", get(library::problem_files))
        .route("/api/scan", post(library::start_scan))
        .route("/api/check", get(library::check_status))
        .route("/api/check", post(library::start_check))
        .fallback(page_file)
        .layer(middleware::from_fn(refuse_other_sites))
        .layer(middleware::from_fn_with_state(
            app.password.clone(),
            login::ask,
        ))
        .layer(axum::Extension(login::Sessions::default()))
        .with_state(app)
}

enum Failure {
    NotFound,
    Database(DbError),
    Provider(ProviderError),
    /// It cannot be done now. The text says why.
    Refused(String),
}

impl From<Refused> for Failure {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::NotFound => Self::NotFound,
            Refused::Database(error) => Self::Database(error),
            refused => Self::Refused(refused.to_string()),
        }
    }
}

impl From<DbError> for Failure {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

impl IntoResponse for Failure {
    fn into_response(self) -> Response {
        match self {
            Self::Refused(reason) => (StatusCode::CONFLICT, reason).into_response(),
            Self::NotFound => (StatusCode::NOT_FOUND, "not found").into_response(),
            Self::Provider(error) => (StatusCode::BAD_GATEWAY, error.to_string()).into_response(),
            Self::Database(error) => {
                tracing::error!(%error, "request failed");
                (StatusCode::INTERNAL_SERVER_ERROR, "database error").into_response()
            }
        }
    }
}

/// The browser sends the login by itself, or there is none. So a page on another
/// site must not be able to make the user's browser change anything here.
async fn refuse_other_sites(request: Request, next: Next) -> Response {
    let site = request.headers().get("sec-fetch-site");
    let from_here = site.is_none_or(|site| site == "same-origin" || site == "none");
    if request.method() == Method::GET || from_here {
        next.run(request).await
    } else {
        (
            StatusCode::FORBIDDEN,
            "requests from other sites are refused",
        )
            .into_response()
    }
}

#[derive(Serialize)]
struct Health {
    name: &'static str,
    version: &'static str,
    database: &'static str,
}

async fn health(State(app): State<App>) -> Response {
    let answer = app
        .db
        .read(|c| c.query_row("SELECT count(*) FROM job_run", [], |_| Ok(())))
        .await;
    let (status, database) = match answer {
        Ok(()) => (StatusCode::OK, "ok"),
        Err(error) => {
            tracing::error!(%error, "health check failed");
            (StatusCode::SERVICE_UNAVAILABLE, "failed")
        }
    };
    let body = Health {
        name: APP_NAME,
        version: APP_VERSION,
        database,
    };
    (status, Json(body)).into_response()
}

async fn page_file(uri: Uri) -> Response {
    let path = match uri.path().trim_start_matches('/') {
        "" => "index.html",
        path => path,
    };
    let Some(file) = PageFiles::get(path) else {
        if path == "index.html" {
            let hint =
                "The pages are not built. Run: npm --prefix web ci && npm --prefix web run build";
            return (StatusCode::SERVICE_UNAVAILABLE, hint).into_response();
        }
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    // The build puts a hash of the content into the names of these files.
    let caching = if path.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    let kind = match path.rsplit_once('.').map(|(_, ending)| ending) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        _ => "application/octet-stream",
    };
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, caching),
        ],
        file.data,
    )
        .into_response()
}
