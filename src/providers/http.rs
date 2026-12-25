//! Asking a service politely: one request at a time, at its pace, and again
//! when it was only busy.

use std::time::Duration;

use reqwest::header::{HeaderMap, RETRY_AFTER};
use reqwest::{Client, StatusCode};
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

/// What an `error` field in an answer means.
pub enum Trouble {
    NotFound,
    Busy,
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
            manners,
        }
    }

    /// `None` means that the service has no such thing.
    pub async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<T>, ProviderError> {
        let mut attempt = 1;
        loop {
            self.wait_for_turn().await;
            let (error, wait) = match self.ask(path, query).await {
                Ok(answer) => {
                    // Back to the agreed pace, little by little.
                    let mut pace = self.pace.lock().await;
                    pace.gap = pace.gap.mul_f64(0.99).max(self.manners.gap);
                    return Ok(answer);
                }
                Err(Failed::ForGood(error)) => return Err(error),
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
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Option<T>, Failed> {
        let request = self.client.get(format!("{}{path}", self.url)).query(query);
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
            status if status.is_server_error() => {
                let error = ProviderError::BadResponse(status.to_string());
                return Err(Failed::Now(error, None));
            }
            status if !status.is_success() => return Err(bad(status.to_string())),
            _ => {}
        }
        let mut body = Vec::new();
        while let Some(part) = answer.chunk().await.map_err(unreachable)? {
            if body.len() + part.len() > LARGEST_BODY {
                return Err(bad("the answer is too long".into()));
            }
            body.extend_from_slice(&part);
        }
        let value: Value =
            serde_json::from_slice(&body).map_err(|_| bad("the answer is not JSON".into()))?;
        if let Some(error) = value.get("error").filter(|error| !error.is_null()) {
            return match (self.manners.trouble)(error) {
                Trouble::NotFound => Ok(None),
                Trouble::Busy => Err(Failed::Now(ProviderError::RateLimited, None)),
                Trouble::Other => Err(bad(error.to_string())),
            };
        }
        serde_json::from_value(value)
            .map(Some)
            .map_err(|error| bad(error.to_string()))
    }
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
