//! The JSON API, and the page files built into the program.

use axum::extract::State;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rust_embed::RustEmbed;
use serde::Serialize;

use crate::db::Db;
use crate::{APP_NAME, APP_VERSION};

#[derive(RustEmbed)]
#[folder = "web/"]
struct PageFiles;

pub fn router(db: Db) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .fallback(page_file)
        .with_state(db)
}

#[derive(Serialize)]
struct Health {
    name: &'static str,
    version: &'static str,
    database: &'static str,
}

async fn health(State(db): State<Db>) -> Response {
    let answer = db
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
        return (StatusCode::NOT_FOUND, "not found").into_response();
    };
    let kind = match path.rsplit_once('.').map(|(_, ending)| ending) {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    };
    ([(header::CONTENT_TYPE, kind)], file.data).into_response()
}

#[cfg(test)]
mod tests {
    use axum::body::{Body, to_bytes};
    use axum::http::Request;
    use tower::ServiceExt;

    use super::*;

    async fn ask(router: &Router, path: &str) -> (StatusCode, String) {
        let request = Request::get(path).body(Body::empty()).unwrap();
        let answer = router.clone().oneshot(request).await.unwrap();
        let status = answer.status();
        let body = to_bytes(answer.into_body(), 100_000).await.unwrap();
        (status, String::from_utf8(body.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn serves_health_and_the_page() {
        let folder = tempfile::tempdir().unwrap();
        let db = Db::open(&folder.path().join("test.db")).unwrap();
        let router = router(db.clone());

        let (status, body) = ask(&router, "/api/health").await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains(r#""database":"ok""#), "{body}");
        assert!(ask(&router, "/").await.1.contains("<!doctype html>"));
        assert_eq!(ask(&router, "/nothing").await.0, StatusCode::NOT_FOUND);

        db.write(|t| t.execute("DROP TABLE job_run", []))
            .await
            .unwrap();
        let (status, _) = ask(&router, "/api/health").await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    }
}
