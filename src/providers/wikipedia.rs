//! Wikipedia: the first paragraphs of an artist's article, found by the link
//! to Wikidata that MusicBrainz keeps.

use std::collections::HashMap;
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{Answer, Biographer, Biography, Outcome, Provider, ProviderError};

pub const URL: &str = "https://en.wikipedia.org/w/api.php";
pub const WIKIDATA_URL: &str = "https://www.wikidata.org/w/api.php";

const MANNERS: Manners = Manners {
    gap: Duration::from_secs(1),
    rest: Duration::from_secs(10),
    forbidden_means_busy: false,
    trouble,
};

fn trouble(error: &Value) -> Trouble {
    match error["code"].as_str() {
        Some("maxlag" | "ratelimited") => Trouble::Busy,
        Some("no-such-entity") => Trouble::NotFound,
        _ => Trouble::Other,
    }
}

pub struct Wikipedia {
    articles: Service,
    items: Service,
}

#[derive(Deserialize)]
struct Items {
    entities: HashMap<String, Item>,
}

#[derive(Deserialize)]
struct Item {
    #[serde(default)]
    sitelinks: HashMap<String, Sitelink>,
}

#[derive(Deserialize)]
struct Sitelink {
    title: String,
}

#[derive(Deserialize)]
struct Pages {
    query: Query,
}

#[derive(Deserialize)]
struct Query {
    pages: Vec<Page>,
}

#[derive(Deserialize)]
struct Page {
    extract: Option<String>,
    fullurl: String,
    /// Holds something only for a list of articles with one name.
    pageprops: Option<Value>,
}

impl Wikipedia {
    pub fn new(client: Client, url: &str, wikidata_url: &str) -> Self {
        Self {
            articles: Service::new(client.clone(), url, MANNERS),
            items: Service::new(client, wikidata_url, MANNERS),
        }
    }

    async fn read(&self, item: &str) -> Result<Option<Biography>, ProviderError> {
        let query = [
            ("action", "wbgetentities"),
            ("format", "json"),
            ("ids", item),
            ("props", "sitelinks"),
            ("sitefilter", "enwiki"),
        ];
        let items: Option<Items> = self.items.get("", &query).await?;
        let title = items.and_then(|mut items| {
            let mut item = items.entities.remove(item)?;
            Some(item.sitelinks.remove("enwiki")?.title)
        });
        let Some(title) = title else {
            return Ok(None);
        };
        let query = [
            ("action", "query"),
            ("format", "json"),
            ("formatversion", "2"),
            ("prop", "extracts|info|pageprops"),
            ("exintro", "1"),
            ("explaintext", "1"),
            ("inprop", "url"),
            ("ppprop", "disambiguation"),
            ("redirects", "1"),
            ("titles", title.as_str()),
        ];
        let pages: Option<Pages> = self.articles.get("", &query).await?;
        Ok(pages.and_then(|pages| {
            let page = pages.query.pages.into_iter().next()?;
            let text = page.extract?.trim().to_owned();
            (!text.is_empty() && page.pageprops.is_none()).then_some(Biography {
                text,
                url: page.fullurl,
            })
        }))
    }
}

impl Provider for Wikipedia {
    fn id(&self) -> &'static str {
        "wikipedia"
    }

    fn name(&self) -> &'static str {
        "Wikipedia"
    }
}

impl Biographer for Wikipedia {
    fn about<'a>(&'a self, _mbid: &'a str, links: &'a [String]) -> Answer<'a, Outcome<Biography>> {
        Box::pin(async move {
            let item = links.iter().find_map(|link| {
                let (_, item) = link.split_once("://www.wikidata.org/wiki/")?;
                item.starts_with('Q').then_some(item)
            });
            match item {
                Some(item) => self.read(item).await.into(),
                None => Outcome::Empty,
            }
        })
    }
}
