//! The settings page.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;

use super::{App, Failure};
use crate::preferences::Preferences;

pub async fn read(State(app): State<App>) -> Result<Json<Preferences>, Failure> {
    Ok(Json(app.db.read(Preferences::load).await?))
}

pub async fn save(
    State(app): State<App>,
    Json(preferences): Json<Preferences>,
) -> Result<StatusCode, Failure> {
    if let Some(problem) = preferences.problem() {
        return Err(Failure::Refused(problem));
    }
    app.db.write(move |tx| preferences.save(tx)).await?;
    Ok(StatusCode::NO_CONTENT)
}
