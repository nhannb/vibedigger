//! Album covers, from whichever address a provider gave.

use reqwest::Client;

use super::http;
use crate::contracts::{Answer, Outcome, Pictures, Provider};

pub struct WebPictures(Client);

impl WebPictures {
    pub fn new(client: Client) -> Self {
        Self(client)
    }
}

impl Provider for WebPictures {
    fn id(&self) -> &'static str {
        "web"
    }

    fn name(&self) -> &'static str {
        "the web"
    }
}

impl Pictures for WebPictures {
    fn picture<'a>(&'a self, url: &'a str) -> Answer<'a, Outcome<Vec<u8>>> {
        Box::pin(async move { http::download(&self.0, url).await.into() })
    }

    /// Only the Cover Art Archive: each of its pictures is a redirect or two to
    /// the Internet Archive, and the browser asks for them again every visit.
    fn is_slow(&self, url: &str) -> bool {
        let id = url
            .strip_prefix("https://coverartarchive.org/release-group/")
            .and_then(|rest| rest.strip_suffix("/front-250"));
        id.is_some_and(|id| {
            id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
        })
    }
}
