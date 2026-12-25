//! slskd: searching Soulseek, and fetching one file from one person.
//!
//! Read from slskd's own source. It takes one new search and one new download
//! at a time and answers 429 to the rest, so each kind waits for its turn here.

use std::collections::VecDeque;
use std::time::Duration;

use reqwest::{Client, Method};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex, Semaphore};
use tokio::time::{Instant, sleep, sleep_until};

use super::http::{Manners, Service, Trouble, path_part};
use crate::contracts::{
    Answer, FileSharing, Outcome, Provider, ProviderError, Transfer, TransferState,
};
use crate::rules::quality::Quality;
use crate::rules::search::Offer;

/// SoulSync measured that the Soulseek server bans who searches more often.
const SEARCHES: usize = 35;
const SEARCH_WINDOW: Duration = Duration::from_secs(220);
const SEARCHES_AT_ONCE: usize = 2;
/// slskd ends a search when no result came in for this long.
const QUIET_MS: u64 = 10_000;
const LONGEST_SEARCH: Duration = Duration::from_secs(45);
/// People who answer, and files in all. A search ends early beyond these.
const MOST_PEOPLE: u32 = 200;
const MOST_FILES: u32 = 10_000;

const MANNERS: Manners = Manners {
    gap: Duration::from_millis(50),
    rest: Duration::from_secs(1),
    forbidden_means_busy: false,
    trouble: |_| Trouble::Other,
};

pub struct Slskd {
    service: Service,
    /// When the last searches started, the oldest first.
    started: Mutex<VecDeque<Instant>>,
    running: Semaphore,
    requesting: Mutex<()>,
    poll: Duration,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search {
    #[serde(default)]
    is_complete: bool,
    #[serde(default)]
    response_count: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Person {
    username: String,
    #[serde(default)]
    has_free_upload_slot: bool,
    #[serde(default)]
    queue_length: u64,
    #[serde(default)]
    upload_speed: u64,
    #[serde(default)]
    files: Vec<File>,
    #[serde(default)]
    locked_files: Vec<File>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    filename: String,
    size: u64,
    bit_rate: Option<u32>,
    bit_depth: Option<u32>,
    sample_rate: Option<u32>,
    length: Option<u32>,
    #[serde(default)]
    is_locked: bool,
}

#[derive(Deserialize)]
struct Downloads {
    #[serde(default)]
    directories: Vec<Directory>,
}

#[derive(Deserialize)]
struct Directory {
    #[serde(default)]
    files: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: String,
    filename: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    bytes_transferred: u64,
    place_in_queue: Option<u32>,
    exception: Option<String>,
    requested_at: Option<String>,
}

#[derive(Deserialize)]
struct Requested {
    #[serde(default)]
    enqueued: Vec<Row>,
}

impl From<Row> for Transfer {
    fn from(row: Row) -> Self {
        let has = |flag: &str| row.state.split(',').any(|part| part.trim() == flag);
        let state = if has("Completed") && has("Succeeded") {
            TransferState::Finished
        } else if has("Completed") {
            let reason = row.exception.filter(|text| !text.is_empty());
            TransferState::Failed(reason.unwrap_or(row.state))
        } else if has("InProgress") {
            TransferState::Running
        } else {
            TransferState::Waiting(row.place_in_queue)
        };
        Self {
            id: row.id,
            state,
            done: row.bytes_transferred,
        }
    }
}

impl Slskd {
    pub fn new(client: Client, url: &str, api_key: &str) -> Self {
        let url = format!("{}/api/v0", url.trim_end_matches('/'));
        Self {
            service: Service::new(client, &url, MANNERS).with_header("x-api-key", api_key),
            started: Mutex::default(),
            running: Semaphore::new(SEARCHES_AT_ONCE),
            requesting: Mutex::default(),
            poll: Duration::from_secs(1),
        }
    }

    /// Asks about a running search this often. For tests.
    pub fn with_poll(mut self, poll: Duration) -> Self {
        self.poll = poll;
        self
    }

    /// Starts a search as soon as the limits allow.
    async fn start_search(&self, id: &str, text: &str) -> Result<(), ProviderError> {
        // Held while waiting, so the others queue up behind this one.
        let mut started = self.started.lock().await;
        if started.len() >= SEARCHES
            && let Some(oldest) = started.pop_front()
        {
            sleep_until(oldest + SEARCH_WINDOW).await;
        }
        started.push_back(Instant::now());
        let body = json!({
            "id": id,
            "searchText": text,
            // In milliseconds, whatever slskd's own comment says: it goes
            // unchanged to Soulseek.NET, which reads it so.
            "searchTimeout": QUIET_MS,
            "responseLimit": MOST_PEOPLE,
            "fileLimit": MOST_FILES,
        });
        let sent = self
            .service
            .send::<Value>(Method::POST, "/searches", &[], Some(&body));
        sent.await.map(drop)
    }

    async fn read_search(&self, id: &str) -> Result<Vec<Offer>, ProviderError> {
        let path = format!("/searches/{}", path_part(id));
        let gone = || ProviderError::BadResponse("the search is gone".into());
        let end = Instant::now() + LONGEST_SEARCH;
        let mut is_stopped = false;
        let mut found = 0;
        loop {
            sleep(self.poll).await;
            let search: Search = self.service.get(&path, &[]).await?.ok_or_else(gone)?;
            if search.is_complete {
                found = search.response_count;
                break;
            }
            if is_stopped {
                break;
            }
            if Instant::now() > end {
                is_stopped = true;
                self.service
                    .send::<Value>(Method::PUT, &path, &[], None)
                    .await?;
            }
        }
        let answers = format!("{path}/responses");
        let mut people: Vec<Person> = self.service.get(&answers, &[]).await?.unwrap_or_default();
        if people.is_empty() && found > 0 {
            // It stores them just after it says that it is done.
            sleep(self.poll).await;
            people = self.service.get(&answers, &[]).await?.unwrap_or_default();
        }
        Ok(people.into_iter().flat_map(offers).collect())
    }

    async fn drop_search_now(&self, id: &str) -> Result<(), ProviderError> {
        let path = format!("/searches/{}", path_part(id));
        let gone = self
            .service
            .send::<Value>(Method::DELETE, &path, &[], None)
            .await;
        gone.map(drop)
    }
}

fn offers(person: Person) -> impl Iterator<Item = Offer> {
    let locked = person.locked_files.into_iter().map(|file| (file, true));
    let files = person.files.into_iter().map(|file| (file, false));
    files.chain(locked).map(move |(file, is_locked)| {
        let name = file.filename.rsplit(['\\', '/']).next().unwrap_or_default();
        let ending = name.rsplit_once('.').map(|(_, ending)| ending);
        Offer {
            user: person.username.clone(),
            size: file.size,
            quality: Quality {
                format: ending.unwrap_or_default().to_lowercase(),
                bitrate: file.bit_rate,
                sample_rate: file.sample_rate,
                bit_depth: file.bit_depth,
            },
            seconds: file.length.filter(|&seconds| seconds > 0),
            is_locked: is_locked || file.is_locked,
            has_free_slot: person.has_free_upload_slot,
            queue: person.queue_length,
            speed: person.upload_speed,
            path: file.filename,
        }
    })
}

/// "2026-12-25T06:11:06.123Z" as Unix seconds.
fn unix_time(text: &str) -> Option<i64> {
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    // Days since 1 March of year 0, which puts the leap day last.
    let (y, m) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1 - 719_468;
    Some(days * 86_400 + number(11..13)? * 3600 + number(14..16)? * 60 + number(17..19)?)
}

impl Provider for Slskd {
    fn id(&self) -> &'static str {
        "slskd"
    }

    fn name(&self) -> &'static str {
        "slskd"
    }
}

impl FileSharing for Slskd {
    fn check(&self) -> Answer<'_, Result<(), ProviderError>> {
        Box::pin(async move {
            let state: Option<Value> = self.service.get("/application", &[]).await?;
            let server = state.as_ref().and_then(|state| state.get("server"));
            let is_connected = server.and_then(|server| server.get("isLoggedIn")?.as_bool());
            if is_connected == Some(false) {
                let text = "it is not logged in to Soulseek";
                return Err(ProviderError::BadResponse(text.into()));
            }
            Ok(())
        })
    }

    fn search<'a>(&'a self, id: &'a str, text: &'a str) -> Answer<'a, Outcome<Vec<Offer>>> {
        Box::pin(async move {
            let _running = self.running.acquire().await;
            let found = match self.start_search(id, text).await {
                Ok(()) => self.read_search(id).await,
                Err(error) => Err(error),
            };
            if let Err(error) = self.drop_search_now(id).await {
                tracing::warn!(%error, "could not remove a search");
            }
            Outcome::list(found.map(Some))
        })
    }

    fn drop_search<'a>(&'a self, id: &'a str) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(self.drop_search_now(id))
    }

    fn request<'a>(
        &'a self,
        user: &'a str,
        path: &'a str,
        size: u64,
    ) -> Answer<'a, Result<Option<String>, ProviderError>> {
        Box::pin(async move {
            let _turn = self.requesting.lock().await;
            let at = format!("/transfers/downloads/{}", path_part(user));
            let body = json!([{ "filename": path, "size": size }]);
            let answer: Option<Option<Requested>> = self
                .service
                .send(Method::POST, &at, &[], Some(&body))
                .await?;
            // Older versions answer nothing.
            let rows = answer.flatten().map(|answer| answer.enqueued);
            let ours = rows.into_iter().flatten().find(|row| row.filename == path);
            Ok(ours.map(|row| row.id))
        })
    }

    fn find_transfer<'a>(
        &'a self,
        user: &'a str,
        path: &'a str,
        since: i64,
    ) -> Answer<'a, Outcome<Transfer>> {
        Box::pin(async move {
            let at = format!("/transfers/downloads/{}", path_part(user));
            let found: Result<Option<Downloads>, _> = self.service.get(&at, &[]).await;
            Outcome::from(found.map(|downloads| {
                let rows = downloads.into_iter().flat_map(|d| d.directories);
                let rows = rows.flat_map(|directory| directory.files);
                let mut ours = rows.filter(|row| {
                    let asked_at = row.requested_at.as_deref().and_then(unix_time);
                    row.filename == path
                        && (!row.state.contains("Completed")
                            || asked_at.is_some_and(|at| at >= since))
                });
                ours.next().map(Transfer::from)
            }))
        })
    }

    fn transfer<'a>(&'a self, user: &'a str, id: &'a str) -> Answer<'a, Outcome<Transfer>> {
        Box::pin(async move {
            let at = format!("/transfers/downloads/{}/{}", path_part(user), path_part(id));
            let row: Result<Option<Row>, _> = self.service.get(&at, &[]).await;
            Outcome::from(row.map(|row| row.map(Transfer::from)))
        })
    }

    fn drop_transfer<'a>(
        &'a self,
        user: &'a str,
        id: &'a str,
    ) -> Answer<'a, Result<(), ProviderError>> {
        Box::pin(async move {
            let at = format!("/transfers/downloads/{}/{}", path_part(user), path_part(id));
            let remove = [("remove", "true")];
            let gone = self
                .service
                .send::<Value>(Method::DELETE, &at, &remove, None)
                .await;
            gone.map(drop)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read() {
        assert_eq!(unix_time("1970-01-01T00:00:00"), Some(0));
        assert_eq!(unix_time("2026-12-25T06:11:06.123Z"), Some(1_798_179_066));
        assert_eq!(unix_time("2024-02-29T23:59:59Z"), Some(1_709_251_199));
        assert_eq!(unix_time("soon"), None);
    }
}
