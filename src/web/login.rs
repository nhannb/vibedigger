//! One password for the whole app, asked for by the browser itself.

use std::time::Duration;

use axum::extract::{Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use subtle::ConstantTimeEq;

use crate::config::Secret;

/// Makes guessing slow.
const AFTER_WRONG: Duration = Duration::from_secs(1);

pub async fn ask(State(password): State<Option<Secret>>, request: Request, next: Next) -> Response {
    // Whatever watches the container has no password.
    let is_health = request.uri().path() == "/api/health";
    let Some(password) = password.filter(|_| !is_health) else {
        return next.run(request).await;
    };
    let sent = request.headers().get(header::AUTHORIZATION);
    if let Some(sent) = sent {
        let sent = sent.to_str().ok().and_then(password_in);
        if sent.is_some_and(|sent| bool::from(sent.as_slice().ct_eq(password.expose().as_bytes())))
        {
            return next.run(request).await;
        }
        tokio::time::sleep(AFTER_WRONG).await;
    }
    let ask = [(
        header::WWW_AUTHENTICATE,
        r#"Basic realm="vibedigger", charset="UTF-8""#,
    )];
    (StatusCode::UNAUTHORIZED, ask, "a password is needed").into_response()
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
