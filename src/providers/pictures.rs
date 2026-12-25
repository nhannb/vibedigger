//! Album covers, from whichever address a provider gave.

use async_trait::async_trait;
use reqwest::Client;

use super::http;
use crate::contracts::{Outcome, Pictures, Provider};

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

#[async_trait]
impl Pictures for WebPictures {
    async fn picture(&self, url: &str) -> Outcome<Vec<u8>> {
        http::download(&self.0, url).await.into()
    }
}
