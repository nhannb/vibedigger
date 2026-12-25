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
}
