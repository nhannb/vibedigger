//! Asking a service politely: one request at a time, at its pace, and again
//! when it was only busy.

use std::time::Duration;

use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, RETRY_AFTER};
use reqwest::{Client, Method, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::Mutex;
use tokio::time::{Instant, sleep, sleep_until};

use crate::contracts::ProviderError;
use crate::{APP_NAME, APP_VERSION};

const ATTEMPTS: u32 = 3;
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// The largest real answers are well under 1 MB.
const LARGEST_BODY: usize = 8 * 1024 * 1024;
/// A longer error text is a web page, and not for people.
const LONGEST_REASON: usize = 300;

/// `contact` is a web address or email for the services to complain to.
pub fn client(contact: Option<&str>) -> anyhow::Result<Client> {
    let contact = contact.map(|c| format!(" ( {c} )")).unwrap_or_default();
    let client = Client::builder()
        .user_agent(format!("{APP_NAME}/{APP_VERSION}{contact}"))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(1)
        .pool_idle_timeout(Duration::from_secs(30))
        .build()?;
    Ok(client)
}

/// For services of the user's own that can take long to answer. It does not
/// follow redirects, and sends no contact.
pub fn patient_client() -> anyhow::Result<Client> {
    let client = Client::builder()
        .user_agent(format!("{APP_NAME}/{APP_VERSION}"))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(120))
        .redirect(reqwest::redirect::Policy::none())
        .pool_max_idle_per_host(1)
        .pool_idle_timeout(Duration::from_secs(30))
        .build()?;
    Ok(client)
}

/// What an `error` field in an answer means.
pub enum Trouble {
    NotFound,
    Busy,
    /// The key or token is wrong.
    Refused,
    Other,
}

/// How a service wants to be asked.
#[derive(Debug, Clone, Copy)]
pub struct Manners {
    /// The least time between the starts of two requests.
    pub gap: Duration,
    /// How long to leave it alone when it is busy and does not say how long.
    pub rest: Duration,
    /// The service answers 403 to too many requests.
    pub forbidden_means_busy: bool,
    /// Reads the `error` field that some services send with status 200.
    pub trouble: fn(&Value) -> Trouble,
}

pub struct Service {
    client: Client,
    url: String,
    manners: Manners,
    /// Sent with every request, such as a key.
    headers: HeaderMap,
    pace: Mutex<Pace>,
}

struct Pace {
    /// When the next request may start.
    next: Instant,
    /// The time between two requests. It grows while the service refuses.
    gap: Duration,
}

/// The gap grows to at most this many times the agreed one.
const SLOWEST: u32 = 4;

enum Failed {
    /// Asking again may help.
    Now(ProviderError, Option<Duration>),
    ForGood(ProviderError),
}

impl Service {
    pub fn new(client: Client, url: &str, manners: Manners) -> Self {
        Self {
            client,
            url: url.trim_end_matches('/').to_owned(),
            pace: Mutex::new(Pace {
                next: Instant::now(),
                gap: manners.gap,
            }),
            headers: HeaderMap::new(),
            manners,
        }
    }

    /// Sends a key or token with every request. One that cannot be sent is
    /// left out, and the service then refuses the requests.
    pub fn with_header(mut self, name: &'static str, secret: &str) -> Self {
        if let Ok(mut value) = HeaderValue::from_str(secret) {
            value.set_sensitive(true);
            self.headers.insert(HeaderName::from_static(name), value);
        }
        self
    }

    /// `None` means that the service has no such thing.
    pub async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<T>, ProviderError> {
        self.send(Method::GET, path, query, None).await
    }

    /// Any other request. An empty answer reads as `null`.
    ///
    /// A POST is only repeated when the service was too busy to look at it.
    /// After any other failure it may have been carried out.
    pub async fn send<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Option<T>, ProviderError> {
        let mut attempt = 1;
        loop {
            self.wait_for_turn().await;
            let (error, wait) = match self.ask(&method, path, query, body).await {
                Ok(answer) => {
                    // Back to the agreed pace, little by little.
                    let mut pace = self.pace.lock().await;
                    pace.gap = pace.gap.mul_f64(0.99).max(self.manners.gap);
                    return Ok(answer);
                }
                Err(Failed::ForGood(error)) => return Err(error),
                Err(Failed::Now(error, _))
                    if method == Method::POST && error != ProviderError::RateLimited =>
                {
                    return Err(error);
                }
                Err(Failed::Now(error, wait)) => (error, wait),
            };
            tracing::warn!(url = self.url, path, %error, attempt, "request failed");
            if error == ProviderError::RateLimited {
                // For every request to this service, not only this one.
                let rest = wait.unwrap_or(self.manners.rest).min(LONGEST_WAIT);
                let mut pace = self.pace.lock().await;
                pace.gap = pace.gap.mul_f64(1.25).min(self.manners.gap * SLOWEST);
                // MusicBrainz asks for a rest of no time at all, and then
                // refuses again.
                let rest = rest.max(pace.gap * 2 * attempt);
                pace.next = pace.next.max(Instant::now() + rest);
            } else if attempt < ATTEMPTS {
                sleep(self.manners.gap * attempt).await;
            }
            if attempt == ATTEMPTS {
                return Err(error);
            }
            attempt += 1;
        }
    }

    async fn wait_for_turn(&self) {
        let turn = {
            let mut pace = self.pace.lock().await;
            let turn = pace.next.max(Instant::now());
            pace.next = turn + pace.gap;
            turn
        };
        sleep_until(turn).await;
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        method: &Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<&Value>,
    ) -> Result<Option<T>, Failed> {
        let mut request = self
            .client
            .request(method.clone(), format!("{}{path}", self.url))
            .headers(self.headers.clone())
            .query(query);
        if let Some(body) = body {
            request = request
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_string());
        }
        let unreachable = |error: reqwest::Error| {
            // The address holds nothing secret, but it makes a long message.
            Failed::Now(
                ProviderError::Unreachable(innermost(&error.without_url())),
                None,
            )
        };
        let bad = |text: String| Failed::ForGood(ProviderError::BadResponse(text));
        let mut answer = request.send().await.map_err(unreachable)?;
        let status = answer.status();
        match status {
            StatusCode::NOT_FOUND | StatusCode::GONE => return Ok(None),
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => {
                let wait = retry_after(answer.headers());
                return Err(Failed::Now(ProviderError::RateLimited, wait));
            }
            StatusCode::FORBIDDEN if self.manners.forbidden_means_busy => {
                return Err(Failed::Now(ProviderError::RateLimited, None));
            }
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                return Err(Failed::ForGood(ProviderError::Unauthorized));
            }
            _ => {}
        }
        let mut body = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(unreachable)? {
            if body.len() + part.len() > LARGEST_BODY {
                return Err(bad("the answer is too long".into()));
            }
            body.extend_from_slice(&part);
        }
        let value: Option<Value> = if body.is_empty() {
            Some(Value::Null)
        } else {
            serde_json::from_slice(&body).ok()
        };
        // Some services explain a refusal in the same way as other trouble.
        let is_explained = |value: &Value| value.get("error").is_some_and(|e| !e.is_null());
        if !status.is_success() && !value.as_ref().is_some_and(is_explained) {
            let error = ProviderError::BadResponse(with_reason(status, &body, value.as_ref()));
            return Err(if status.is_server_error() {
                Failed::Now(error, None)
            } else {
                Failed::ForGood(error)
            });
        }
        let value = value.ok_or_else(|| bad("the answer is not JSON".into()))?;
        if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
            return match (self.manners.trouble)(error) {
                Trouble::NotFound => Ok(None),
                Trouble::Busy => Err(Failed::Now(ProviderError::RateLimited, None)),
                Trouble::Refused => Err(Failed::ForGood(ProviderError::Unauthorized)),
                Trouble::Other => Err(bad(error.to_string())),
            };
        }
        serde_json::from_value(value)
            .map(Some)
            .map_err(|error| bad(error.to_string()))
    }
}

/// The status, and the text that came with it if a person can read it.
fn with_reason(status: StatusCode, body: &[u8], value: Option<&Value>) -> String {
    let text = match value {
        Some(Value::String(text)) => text,
        Some(_) => "",
        None => std::str::from_utf8(body).unwrap_or_default().trim(),
    };
    if text.is_empty() || text.len() > LONGEST_REASON || text.starts_with('<') {
        status.to_string()
    } else {
        format!("{status}: {text}")
    }
}

/// Fetches a file from an address that a provider gave. `None` if it is gone.
pub async fn download(client: &Client, url: &str) -> Result<Option<Vec<u8>>, ProviderError> {
    let unreachable =
        |error: reqwest::Error| ProviderError::Unreachable(innermost(&error.without_url()));
    let mut answer = client.get(url).send().await.map_err(unreachable)?;
    let status = answer.status();
    if matches!(status, StatusCode::NOT_FOUND | StatusCode::GONE) {
        return Ok(None);
    }
    if !status.is_success() {
        return Err(ProviderError::BadResponse(status.to_string()));
    }
    let mut body = Vec::new();
    while let Some(part) = answer.chunk().await.map_err(unreachable)? {
        if body.len() + part.len() > LARGEST_BODY {
            return Err(ProviderError::BadResponse("the file is too long".into()));
        }
        body.extend_from_slice(&part);
    }
    Ok(Some(body))
}

/// One part of a path, with everything escaped that could end it.
pub fn path_part(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            escaped.push(char::from(byte));
        } else {
            escaped.push_str(&format!("%{byte:02X}"));
        }
    }
    escaped
}

fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let seconds = headers
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(Duration::from_secs(seconds))
}

/// The cause at the bottom, such as "connection refused". The errors around it
/// only say that sending failed.
fn innermost(error: &dyn std::error::Error) -> String {
    let mut inner = error;
    while let Some(source) = inner.source() {
        inner = source;
    }
    inner.to_string()
}
