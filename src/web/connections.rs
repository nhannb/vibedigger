//! The addresses and keys of the download services, on the settings page.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Serialize;

use super::{App, Failure};
use crate::connections::{Refusal, View};

#[derive(Serialize)]
pub struct Saved {
    message: String,
}

impl From<Refusal> for Failure {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Unknown => Self::NotFound,
            // The page adds the full stop.
            Refusal::Because(reason) => Self::Refused(reason.trim_end_matches('.').into()),
            Refusal::Database(error) => Self::Database(error),
        }
    }
}

pub async fn read(State(app): State<App>) -> Result<Json<View>, Failure> {
    Ok(Json(app.connections.view().await?))
}

pub async fn save(
    State(app): State<App>,
    Path(service): Path<String>,
    Json(form): Json<BTreeMap<String, String>>,
) -> Result<Json<Saved>, Failure> {
    let message = app.connections.save(&service, form).await?;
    app.downloads.connections_changed().await?;
    Ok(Json(Saved { message }))
}

pub async fn reset(
    State(app): State<App>,
    Path(service): Path<String>,
) -> Result<StatusCode, Failure> {
    app.connections.reset(&service).await?;
    app.downloads.connections_changed().await?;
    Ok(StatusCode::NO_CONTENT)
}
