//! What the settings page is told about the connections.
#![allow(clippy::unwrap_used)]

mod common;

use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt;
use vibedigger::config::Config;
use vibedigger::connections::Connections;
use vibedigger::db::Db;
use vibedigger::providers::Providers;
use vibedigger::web::router;

/// What `GET /api/connections` answers over these settings.
async fn connections(settings: &str) -> String {
    let folder = tempfile::tempdir().unwrap();
    let db = Db::open(&folder.path().join("test.db")).unwrap();
    let mut config: Config = toml::from_str(settings).unwrap();
    config.listen = ([127, 0, 0, 1], 1).into();
    let providers = Providers::new(&config).unwrap();
    let mut app = common::app(&db, folder.path(), providers.clone());
    let connections = Connections::new(&config, db, &providers);
    connections.start().await.unwrap();
    app.connections = Arc::new(connections);
    let request = Request::builder()
        .uri("/api/connections")
        .header("host", "localhost")
        .body(Body::empty())
        .unwrap();
    let answer = router(app).oneshot(request).await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    let body = to_bytes(answer.into_body(), 100_000).await.unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}

#[tokio::test]
async fn the_page_learns_whether_plex_and_acoustid_are_set_up() {
    let none: Value = serde_json::from_str(&connections("").await).unwrap();
    assert_eq!(
        (&none["plex"], &none["acoustid"]),
        (&json!(false), &json!(false))
    );
    let shown = connections(
        "[media_server]\nprovider = 'plex'\nurl = 'http://plex.invalid:32400'\n\
         token = 'made-up-token'\n\
         [acoustid]\napp_key = 'made-up-app-key'\nuser_key = 'made-up-user-key'",
    )
    .await;
    let set: Value = serde_json::from_str(&shown).unwrap();
    assert_eq!(
        (&set["plex"], &set["acoustid"]),
        (&json!(true), &json!(true))
    );
    // Only that they are set up: no key and no address.
    for secret in ["made-up", "plex.invalid", "32400"] {
        assert!(!shown.contains(secret), "{secret} is shown: {shown}");
    }
}
