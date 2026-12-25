//! Wikipedia: the first paragraphs of an artist's article, found by the link
//! to Wikidata that MusicBrainz keeps. In English, or else in a language that
//! has an article.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use super::http::{Manners, Service, Trouble};
use crate::contracts::{Answer, Biographer, Biography, Outcome, Provider, ProviderError};

pub const URL: &str = "https://{language}.wikipedia.org/w/api.php";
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

/// Written by programs for nearly everybody, so they say little.
const BY_PROGRAMS: [&str; 3] = ["arz", "ceb", "war"];

pub struct Wikipedia {
    client: Client,
    /// With `{language}` in it.
    url: String,
    /// One service for each language that was needed.
    articles: Mutex<HashMap<String, Arc<Service>>>,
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
            client: client.clone(),
            url: url.to_owned(),
            articles: Mutex::default(),
            items: Service::new(client, wikidata_url, MANNERS),
        }
    }

    fn in_language(&self, language: &str) -> Arc<Service> {
        let mut articles = self.articles.lock().unwrap_or_else(PoisonError::into_inner);
        let service = articles.entry(language.to_owned()).or_insert_with(|| {
            let url = self.url.replace("{language}", language);
            Arc::new(Service::new(self.client.clone(), &url, MANNERS))
        });
        Arc::clone(service)
    }

    async fn read(&self, item: &str) -> Result<Option<Biography>, ProviderError> {
        let query = [
            ("action", "wbgetentities"),
            ("format", "json"),
            ("ids", item),
            ("props", "sitelinks"),
        ];
        let items: Option<Items> = self.items.get("", &query).await?;
        let title = items.and_then(|mut items| {
            let mut item = items.entities.remove(item)?;
            let language = best_language(item.sitelinks.keys())?;
            let link = item.sitelinks.remove(&format!("{language}wiki"))?;
            Some((language.replace('_', "-"), link.title))
        });
        let Some((language, title)) = title else {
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
        let pages: Option<Pages> = self.in_language(&language).get("", &query).await?;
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

/// English, or the first other one. Of an artist whom English does not have,
/// there is mostly just the article in their own language.
fn best_language<'a>(sites: impl Iterator<Item = &'a String>) -> Option<String> {
    let languages = sites.filter_map(|site| {
        let language = site.strip_suffix("wiki")?;
        // "commonswiki" and the like are no languages.
        let is_language = language.contains('_') || matches!(language.len(), 2 | 3);
        (is_language && !BY_PROGRAMS.contains(&language)).then_some(language)
    });
    let best = languages.min_by_key(|language| (*language != "en", language.to_string()));
    best.map(str::to_owned)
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
