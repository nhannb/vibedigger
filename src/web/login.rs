//! One password for the whole app, with browser sessions and Basic access for API clients.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use subtle::ConstantTimeEq;

use crate::config::Secret;

/// Makes guessing slow.
const AFTER_WRONG: Duration = Duration::from_secs(1);

const LIFETIME: Duration = Duration::from_secs(7 * 86400);

#[derive(Clone, Default)]
pub struct Sessions(Arc<Mutex<VecDeque<(String, Instant)>>>);

fn cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(|s| s.split(';'))
        .find_map(|s| s.trim().strip_prefix("vibedigger_session="))
}

impl Sessions {
    fn valid(&self, headers: &HeaderMap) -> bool {
        cookie(headers).is_some_and(|id| {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .any(|(key, time)| key == id && time.elapsed() < LIFETIME)
        })
    }

    fn remove(&self, headers: &HeaderMap) {
        if let Some(id) = cookie(headers) {
            self.0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .retain(|(key, _)| key != id);
        }
    }
}

pub async fn status(
    State(app): State<super::App>,
    Extension(sessions): Extension<Sessions>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let state = if app.password.is_none() {
        "open"
    } else if sessions.valid(&headers) {
        "active"
    } else {
        "locked"
    };
    ([(header::CACHE_CONTROL, "no-store")], Json(state))
}

#[derive(serde::Deserialize)]
pub struct Login {
    password: String,
}

pub async fn sign_in(
    State(app): State<super::App>,
    Extension(sessions): Extension<Sessions>,
    headers: HeaderMap,
    Json(input): Json<Login>,
) -> Response {
    let Some(password) = app.password else {
        return StatusCode::NO_CONTENT.into_response();
    };
    if !matches_password(&password, input.password.as_bytes()) {
        tokio::time::sleep(AFTER_WRONG).await;
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let mut bytes = [0; 32];
    if getrandom::fill(&mut bytes).is_err() {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }
    let id = BASE64_STANDARD.encode(bytes);
    sessions.remove(&headers);
    let mut entries = sessions
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if entries.len() >= 64 {
        entries.pop_front();
    }
    entries.push_back((id.clone(), Instant::now()));
    set_cookie(&headers, &id, LIFETIME.as_secs())
}

pub async fn sign_out(Extension(sessions): Extension<Sessions>, headers: HeaderMap) -> Response {
    sessions.remove(&headers);
    set_cookie(&headers, "", 0)
}

fn set_cookie(headers: &HeaderMap, id: &str, seconds: u64) -> Response {
    // The app also runs over plain HTTP on a local network.
    let secure = if headers
        .get(header::ORIGIN)
        .is_some_and(|v| v.as_bytes().starts_with(b"https://"))
    {
        "; Secure"
    } else {
        ""
    };
    let value = format!(
        "vibedigger_session={id}; Path=/; Max-Age={seconds}; HttpOnly; SameSite=Strict{secure}"
    );
    (
        StatusCode::NO_CONTENT,
        [
            (header::SET_COOKIE, value),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
    )
        .into_response()
}

fn matches_password(password: &Secret, sent: &[u8]) -> bool {
    sent.ct_eq(password.expose().as_bytes()).into()
}

pub async fn ask(
    State(password): State<Option<Secret>>,
    Extension(sessions): Extension<Sessions>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path();
    let public = matches!(
        path,
        "/" | "/index.html" | "/favicon.svg" | "/api/health" | "/api/session"
    ) || path.starts_with("/assets/");
    let Some(password) = password.filter(|_| !public) else {
        return next.run(request).await;
    };
    if sessions.valid(request.headers()) {
        return next.run(request).await;
    }
    if let Some(sent) = request.headers().get(header::AUTHORIZATION) {
        let sent = sent.to_str().ok().and_then(password_in);
        if sent.is_some_and(|sent| matches_password(&password, &sent)) {
            return next.run(request).await;
        }
        tokio::time::sleep(AFTER_WRONG).await;
    }
    (StatusCode::UNAUTHORIZED, "a password is needed").into_response()
}

/// The part after the user name, which does not matter.
fn password_in(header: &str) -> Option<Vec<u8>> {
    let (scheme, text) = header.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let text = BASE64_STANDARD.decode(text.trim()).ok()?;
    let colon = text.iter().position(|&byte| byte == b':')?;
    Some(text[colon + 1..].to_vec())
}
