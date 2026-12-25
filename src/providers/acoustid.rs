//! AcoustID: which recording a fingerprint is.

use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{Answer, Outcome, Provider, ProviderError, SoundRegistry};
use crate::rules::verify::Recording;

pub const URL: &str = "https://api.acoustid.org/v2";

/// Three requests a second are allowed.
const MANNERS: Manners = Manners {
    gap: Duration::from_millis(340),
    rest: Duration::from_secs(5),
    forbidden_means_busy: false,
    trouble,
};

fn trouble(error: &Value) -> Trouble {
    match error.get("code").and_then(Value::as_i64) {
        // A wrong app key, a wrong user key, and from 2027 a missing user key.
        Some(4 | 6 | 21) => Trouble::Refused,
        Some(14) => Trouble::Busy,
        _ => Trouble::Other,
    }
}

pub struct AcoustId {
    service: Service,
    app_key: String,
}

#[derive(Deserialize)]
struct Found {
    #[serde(default)]
    results: Vec<Sound>,
}

#[derive(Deserialize)]
struct Sound {
    score: f64,
    #[serde(default)]
    recordings: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    id: String,
    /// Missing where nobody has named the recording.
    title: Option<String>,
    duration: Option<f64>,
    #[serde(default)]
    artists: Vec<Artist>,
}

#[derive(Deserialize)]
struct Artist {
    name: String,
    #[serde(default)]
    joinphrase: String,
}

impl AcoustId {
    pub fn new(client: Client, url: &str, app_key: &str, user_key: &str) -> Self {
        Self {
            service: Service::new(client, url, MANNERS).with_header("acoustid-user-key", user_key),
            app_key: app_key.to_owned(),
        }
    }

    async fn look_up(
        &self,
        fingerprint: &str,
        seconds: u32,
    ) -> Result<Option<Found>, ProviderError> {
        let seconds = seconds.to_string();
        let query = [
            ("client", self.app_key.as_str()),
            ("format", "json"),
            ("meta", "recordings"),
            ("duration", &seconds),
            ("fingerprint", fingerprint),
        ];
        self.service.get("/lookup", &query).await
    }
}

impl Provider for AcoustId {
    fn id(&self) -> &'static str {
        "acoustid"
    }

    fn name(&self) -> &'static str {
        "AcoustID"
    }
}

impl SoundRegistry for AcoustId {
    fn check(&self) -> Answer<'_, Result<(), ProviderError>> {
        // No real fingerprint: the keys are looked at first.
        const NOTHING: &str = "AQADtMkWaYkSZRGO";
        Box::pin(async move {
            match self.look_up(NOTHING, 10).await {
                // It got past the keys and did not like the fingerprint.
                Err(ProviderError::BadResponse(text)) if text.contains("fingerprint") => Ok(()),
                answer => answer.map(drop),
            }
        })
    }

    fn identify<'a>(
        &'a self,
        fingerprint: &'a str,
        seconds: u32,
    ) -> Answer<'a, Outcome<Vec<Recording>>> {
        Box::pin(async move {
            let found = self.look_up(fingerprint, seconds).await;
            Outcome::list(found.map(|found| {
                let sounds = found.into_iter().flat_map(|found| found.results);
                let recordings = sounds.flat_map(|sound| {
                    let named = sound.recordings.into_iter();
                    named.filter_map(move |row| {
                        let mut artist = String::new();
                        for one in row.artists {
                            artist.push_str(&one.name);
                            artist.push_str(&one.joinphrase);
                        }
                        Some(Recording {
                            id: row.id,
                            title: row.title?,
                            artist,
                            score: Some(sound.score),
                            seconds: row.duration,
                            ..Recording::default()
                        })
                    })
                });
                Some(recordings.collect())
            }))
        })
    }
}
