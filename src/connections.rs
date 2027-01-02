//! The addresses and keys of the download services. The environment and the
//! settings file give the defaults, and what is saved on the settings page
//! takes their place.

use std::collections::BTreeMap;
use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::Mutex;

use crate::config::{Config, Prowlarr, QBittorrent, Slskd};
use crate::contracts::{FileSharing, MediaServer, ProviderError};
use crate::db::{Db, DbError};
use crate::providers::{self, Live, Providers, Torrents};

const KEY: &str = "connections";

struct Field {
    name: &'static str,
    /// Never sent back to the browser.
    is_secret: bool,
    /// Belongs to the address, and is not sent to another one.
    of_address: bool,
}

const fn field(name: &'static str, is_secret: bool, of_address: bool) -> Field {
    Field {
        name,
        is_secret,
        of_address,
    }
}

const SERVICES: &[(&str, &[Field])] = &[
    (
        "slskd",
        &[field("url", false, false), field("api_key", true, true)],
    ),
    (
        "prowlarr",
        &[field("url", false, false), field("api_key", true, true)],
    ),
    (
        "qbittorrent",
        &[
            field("url", false, false),
            field("username", false, true),
            field("password", true, true),
            field("category", false, false),
            field("path", false, false),
            field("local_path", false, false),
        ],
    ),
];

type Values = BTreeMap<String, String>;
/// By service.
type Saved = BTreeMap<String, Values>;

#[derive(Serialize)]
pub struct View {
    /// False if anyone who reaches the app could change them.
    pub can_change: bool,
    pub services: Vec<Service>,
    /// Whether these are set up, which is done in the settings file only.
    /// Their keys and addresses are not told.
    pub plex: bool,
    pub acoustid: bool,
}

#[derive(Serialize)]
pub struct Service {
    pub id: &'static str,
    /// Something here was saved in the app.
    pub is_changed: bool,
    /// Why it is not in use although it has an address.
    pub problem: Option<String>,
    /// What is in use. A secret is left out.
    pub values: Values,
    /// The secrets that have a value.
    pub secrets_set: Vec<&'static str>,
}

/// Why a change was not made.
#[derive(Debug)]
pub enum Refusal {
    Unknown,
    Because(String),
    Database(DbError),
}

impl From<DbError> for Refusal {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

/// The services as they will be built.
#[derive(Default, PartialEq)]
struct Wanted {
    slskd: Option<Slskd>,
    torrents: Option<(Prowlarr, QBittorrent)>,
    problems: BTreeMap<&'static str, String>,
}

pub struct Connections {
    db: Db,
    defaults: Saved,
    contact: Option<String>,
    can_change: bool,
    sharing: Live<Arc<dyn FileSharing>>,
    torrents: Live<Torrents>,
    media_server: Option<Arc<dyn MediaServer>>,
    has_sounds: bool,
    /// What is in use. Held while it changes.
    used: Mutex<Wanted>,
}

impl Connections {
    pub fn new(config: &Config, db: Db, providers: &Providers) -> Self {
        Self {
            db,
            defaults: defaults(config),
            contact: config.metadata.contact.clone(),
            can_change: !config.is_open_to_others(),
            sharing: providers.sharing.clone(),
            torrents: providers.torrents.clone(),
            media_server: providers.media_server.clone(),
            has_sounds: providers.sounds.is_some(),
            used: Mutex::default(),
        }
    }

    /// Sets the services up as the settings say.
    pub async fn start(&self) -> anyhow::Result<()> {
        let saved = self.db.read(load).await?;
        let mut used = self.used.lock().await;
        self.apply(&mut used, &saved)?;
        for (service, problem) in &used.problems {
            tracing::warn!("{service} is off: {problem}");
        }
        Ok(())
    }

    pub async fn view(&self) -> Result<View, DbError> {
        let used = self.used.lock().await;
        let saved = self.db.read(load).await?;
        let services = SERVICES.iter().map(|&(id, fields)| {
            let effective = self.effective(&saved, id);
            let mut values = Values::new();
            let mut secrets_set = Vec::new();
            for field in fields {
                let Some(value) = effective.get(field.name) else {
                    continue;
                };
                if field.is_secret {
                    secrets_set.push(field.name);
                } else {
                    values.insert(field.name.into(), without_login(value));
                }
            }
            Service {
                id,
                is_changed: saved.contains_key(id),
                problem: used.problems.get(id).cloned(),
                values,
                secrets_set,
            }
        });
        Ok(View {
            can_change: self.can_change,
            services: services.collect(),
            plex: self.media_server.is_some(),
            acoustid: self.has_sounds,
        })
    }

    /// Saves what the form of one service holds. A field that is empty or the
    /// same as the default follows the default. An empty secret stays as it is.
    /// Answers what the service says to the new settings.
    pub async fn save(&self, service: &str, form: Values) -> Result<String, Refusal> {
        let (id, fields) = self.known(service)?;
        let mut used = self.used.lock().await;
        let mut saved = self.db.read(load).await?;
        let before = self.effective(&saved, id);
        let default = self.defaults.get(id).cloned().unwrap_or_default();
        let mut own = saved.remove(id).unwrap_or_default();
        for field in fields.iter().filter(|field| !field.is_secret) {
            let Some(value) = form.get(field.name) else {
                continue;
            };
            let value = value.trim();
            let shown = default.get(field.name).map(|value| without_login(value));
            if value.is_empty() || shown.as_deref() == Some(value) {
                own.remove(field.name);
            } else {
                if field.name == "url" {
                    check_address(value)?;
                }
                own.insert(field.name.into(), value.into());
            }
        }
        let address = |values: &Values| {
            let url = values.get("url").map(|url| url.trim_end_matches('/'));
            url.map(str::to_owned)
        };
        let now = own.get("url").or(default.get("url"));
        let is_moved = address(&before) != now.map(|url| url.trim_end_matches('/').to_owned());
        for field in fields.iter().filter(|field| field.is_secret) {
            match form.get(field.name).filter(|value| !value.is_empty()) {
                Some(value) => own.insert(field.name.into(), value.clone()),
                None if is_moved => own.remove(field.name),
                None => None,
            };
        }
        if !own.is_empty() {
            saved.insert(id.into(), own);
        }
        let effective = self.effective(&saved, id);
        // The key of the old address must not go to the new one by itself.
        for field in fields.iter().filter(|field| field.is_secret) {
            if is_moved
                && before.contains_key(field.name)
                && !effective.contains_key(field.name)
                && effective.contains_key("url")
            {
                let what = field.name.replace('_', " ").replace("api", "API");
                let text = format!("The address changed, so enter the {what} for it too.");
                return Err(Refusal::Because(text));
            }
        }
        if let Some(problem) = self.wanted(&saved).problems.remove(id)
            && !saved.is_empty()
            && !is_about_the_other(&problem)
        {
            return Err(Refusal::Because(problem));
        }
        self.store(&saved).await?;
        self.apply(&mut used, &saved)
            .map_err(|error| Refusal::Because(error.to_string()))?;
        let problem = used.problems.get(id).cloned();
        drop(used);
        Ok(match problem {
            Some(problem) => format!("Saved. {problem}"),
            None => self.answer_of(id).await,
        })
    }

    /// Goes back to what the environment and the settings file say.
    pub async fn reset(&self, service: &str) -> Result<(), Refusal> {
        let (id, _) = self.known(service)?;
        let mut used = self.used.lock().await;
        let mut saved = self.db.read(load).await?;
        saved.remove(id);
        self.store(&saved).await?;
        self.apply(&mut used, &saved)
            .map_err(|error| Refusal::Because(error.to_string()))
    }

    fn known(&self, service: &str) -> Result<(&'static str, &'static [Field]), Refusal> {
        if !self.can_change {
            let text = "Set VIBEDIGGER_PASSWORD first. Without one, anyone who reaches \
                        this page could change these.";
            return Err(Refusal::Because(text.into()));
        }
        let found = SERVICES.iter().find(|(id, _)| *id == service);
        found.copied().ok_or(Refusal::Unknown)
    }

    async fn store(&self, saved: &Saved) -> Result<(), DbError> {
        let text = serde_json::json!(saved).to_string();
        self.db
            .write(move |tx| {
                tx.execute(
                    "INSERT INTO setting (key, value) VALUES (?1, ?2)
                     ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                    [KEY, &text],
                )
            })
            .await?;
        Ok(())
    }

    /// The defaults with what was saved on top.
    fn effective(&self, saved: &Saved, id: &str) -> Values {
        let mut values = self.defaults.get(id).cloned().unwrap_or_default();
        let Some(own) = saved.get(id) else {
            return values;
        };
        let moved = own.get("url").is_some_and(|url| {
            values
                .get("url")
                .is_none_or(|old| old.trim_end_matches('/') != url.trim_end_matches('/'))
        });
        if moved && let Some((_, fields)) = SERVICES.iter().find(|(known, _)| *known == id) {
            for field in fields.iter().filter(|field| field.of_address) {
                values.remove(field.name);
            }
        }
        values.extend(own.clone());
        values
    }

    fn wanted(&self, saved: &Saved) -> Wanted {
        let mut wanted = Wanted::default();
        let mut problem = |id, text: &str| {
            wanted.problems.insert(id, text.to_owned());
        };
        let slskd: Option<Slskd> = read(self.effective(saved, "slskd"));
        let prowlarr: Option<Prowlarr> = read(self.effective(saved, "prowlarr"));
        let client: Option<QBittorrent> = read(self.effective(saved, "qbittorrent"));
        let slskd = slskd.filter(|s| {
            let is_whole = !s.api_key.expose().is_empty();
            if !is_whole {
                problem("slskd", "slskd needs an API key.");
            }
            is_whole
        });
        let prowlarr = prowlarr.filter(|p| {
            let is_whole = !p.api_key.expose().is_empty();
            if !is_whole {
                problem("prowlarr", "Prowlarr needs an API key.");
            }
            is_whole
        });
        let client = client.filter(|c| {
            let text = if c.login().is_err() {
                "qBittorrent needs both a user name and a password, or neither."
            } else if c.local_path.is_some() && c.path.is_none() {
                "The folder here needs the same folder as qBittorrent sees it."
            } else {
                return true;
            };
            problem("qbittorrent", text);
            false
        });
        match (&prowlarr, &client) {
            (Some(_), None) => {
                wanted
                    .problems
                    .entry("prowlarr")
                    .or_insert_with(|| NEEDS_CLIENT.into());
            }
            (None, Some(_)) => {
                wanted
                    .problems
                    .entry("qbittorrent")
                    .or_insert_with(|| NEEDS_SEARCH.into());
            }
            _ => {}
        }
        wanted.slskd = slskd;
        wanted.torrents = prowlarr.zip(client);
        wanted
    }

    /// Builds anew only what changed: a service keeps count of its requests.
    fn apply(&self, used: &mut Wanted, saved: &Saved) -> anyhow::Result<()> {
        let wanted = self.wanted(saved);
        if wanted.slskd != used.slskd {
            let contact = self.contact.as_deref();
            let sharing = wanted.slskd.as_ref();
            let sharing = sharing.map(|settings| providers::file_sharing(contact, settings));
            self.sharing.set(sharing.transpose()?);
        }
        if wanted.torrents != used.torrents {
            let torrents = wanted.torrents.as_ref();
            let torrents = torrents.map(|(search, client)| providers::torrents(search, client));
            self.torrents.set(torrents.transpose()?);
        }
        *used = wanted;
        Ok(())
    }

    /// Asks the service whether the settings work.
    async fn answer_of(&self, id: &str) -> String {
        let say = |name: &str, answer: Result<(), ProviderError>| match answer {
            Ok(()) => format!("Saved. {name} answers."),
            Err(error) => format!("Saved, but {name} does not answer: {error}"),
        };
        match (id, self.sharing.get(), self.torrents.get()) {
            ("slskd", Some(sharing), _) => say(sharing.name(), sharing.check().await),
            ("prowlarr", _, Some(torrents)) => {
                say(torrents.search.name(), torrents.search.check().await)
            }
            ("qbittorrent", _, Some(torrents)) => {
                let answer = torrents.client.check().await.map(|_| ());
                say(torrents.client.name(), answer)
            }
            _ => "Saved.".into(),
        }
    }
}

const NEEDS_CLIENT: &str = "Torrents start when qBittorrent is set up too.";
const NEEDS_SEARCH: &str = "Torrents start when Prowlarr is set up too.";

/// Half of the torrent pair can be saved before the other half.
fn is_about_the_other(problem: &str) -> bool {
    problem == NEEDS_CLIENT || problem == NEEDS_SEARCH
}

fn load(c: &Connection) -> rusqlite::Result<Saved> {
    let text: Option<String> = c
        .prepare_cached("SELECT value FROM setting WHERE key = ?1")?
        .query_row([KEY], |row| row.get(0))
        .optional()?;
    let saved = text.and_then(|text| serde_json::from_str(&text).ok());
    Ok(saved.unwrap_or_default())
}

/// A service's settings, if it has an address.
fn read<T: DeserializeOwned>(values: Values) -> Option<T> {
    values.get("url")?;
    serde_json::from_value(serde_json::json!(values)).ok()
}

/// Leaves out a name and password that are written into an address.
fn without_login(value: &str) -> String {
    let Some((scheme, rest)) = value.split_once("://") else {
        return value.to_owned();
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    format!("{scheme}://{host}{path}")
}

fn check_address(url: &str) -> Result<(), Refusal> {
    let rest = url.strip_prefix("http://");
    let rest = rest.or_else(|| url.strip_prefix("https://"));
    let host = rest.and_then(|rest| rest.split('/').next());
    if host.is_some_and(|host| !host.is_empty() && !host.contains('@')) {
        return Ok(());
    }
    let text = "The address starts with http:// or https://, and holds no password.";
    Err(Refusal::Because(text.into()))
}

fn defaults(config: &Config) -> Saved {
    let mut all = Saved::new();
    let mut add = |id: &str, values: Vec<(&str, Option<String>)>| {
        let values = values.into_iter().filter_map(|(name, value)| {
            let value = value.filter(|value| !value.is_empty())?;
            Some((name.to_owned(), value))
        });
        let values: Values = values.collect();
        all.insert(id.to_owned(), values);
    };
    let text = |path: &std::path::Path| path.to_string_lossy().into_owned();
    if let Some(s) = &config.slskd {
        let key = s.api_key.expose().to_owned();
        add(
            "slskd",
            vec![("url", Some(s.url.clone())), ("api_key", Some(key))],
        );
    }
    if let Some(p) = &config.prowlarr {
        let key = p.api_key.expose().to_owned();
        add(
            "prowlarr",
            vec![("url", Some(p.url.clone())), ("api_key", Some(key))],
        );
    }
    if let Some(c) = &config.qbittorrent {
        let password = c.password.as_ref().map(|p| p.expose().to_owned());
        add(
            "qbittorrent",
            vec![
                ("url", Some(c.url.clone())),
                ("username", c.username.clone()),
                ("password", password),
                ("category", Some(c.category.clone())),
                ("path", c.path.as_deref().map(text)),
                ("local_path", c.local_path.as_deref().map(text)),
            ],
        );
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM_ENV: &str = "[slskd]\nurl = 'http://127.0.0.1:1'\napi_key = 'env-key'";

    fn config(file: &str) -> Config {
        // Listening only here, so that changes are allowed.
        let mut config: Config = toml::from_str(file).unwrap();
        config.listen = ([127, 0, 0, 1], 1).into();
        config
    }

    async fn open(config: &Config, root: &std::path::Path) -> (Connections, Providers) {
        let db = Db::open(&root.join("db")).unwrap();
        let providers = Providers::new(config).unwrap();
        let connections = Connections::new(config, db, &providers);
        connections.start().await.unwrap();
        (connections, providers)
    }

    fn form(fields: &[(&str, &str)]) -> Values {
        let fields = fields.iter();
        fields.map(|(k, v)| ((*k).into(), (*v).into())).collect()
    }

    async fn slskd(connections: &Connections) -> (String, String, bool) {
        let slskd = connections.used.lock().await.slskd.clone().unwrap();
        let is_changed = connections.view().await.unwrap().services[0].is_changed;
        (slskd.url, slskd.api_key.expose().to_owned(), is_changed)
    }

    #[tokio::test]
    async fn a_saved_value_wins_and_a_cleared_one_returns() {
        let root = tempfile::tempdir().unwrap();
        let config = config(FROM_ENV);
        let (connections, providers) = open(&config, root.path()).await;
        assert!(providers.sharing.get().is_some());

        let new_key = form(&[("url", "http://127.0.0.1:1"), ("api_key", "app-key")]);
        connections.save("slskd", new_key).await.unwrap();
        let now = slskd(&connections).await;
        assert_eq!(now, ("http://127.0.0.1:1".into(), "app-key".into(), true));
        // A restart keeps it.
        let (again, _) = open(&config, root.path()).await;
        assert_eq!(slskd(&again).await.1, "app-key");
        let shown = serde_json::to_string(&again.view().await.unwrap()).unwrap();
        assert!(!shown.contains("app-key") && !shown.contains("env-key"));

        again.reset("slskd").await.unwrap();
        let now = slskd(&again).await;
        assert_eq!(now, ("http://127.0.0.1:1".into(), "env-key".into(), false));
    }

    #[tokio::test]
    async fn a_key_is_not_sent_to_another_address() {
        let root = tempfile::tempdir().unwrap();
        let config = config(FROM_ENV);
        let (connections, _) = open(&config, root.path()).await;

        let moved = form(&[("url", "http://127.0.0.1:2"), ("api_key", "")]);
        assert!(matches!(
            connections.save("slskd", moved).await,
            Err(Refusal::Because(_))
        ));
        assert_eq!(slskd(&connections).await.1, "env-key");

        let moved = form(&[("url", "http://127.0.0.1:2"), ("api_key", "other")]);
        connections.save("slskd", moved).await.unwrap();
        // Nor does a key that was saved for one address go on to the next.
        let again = form(&[("url", "http://127.0.0.1:3")]);
        assert!(connections.save("slskd", again).await.is_err());
        // An empty address goes back to the default, and so does its key.
        connections
            .save("slskd", form(&[("url", "")]))
            .await
            .unwrap();
        assert_eq!(slskd(&connections).await.1, "env-key");
    }

    #[tokio::test]
    async fn torrents_start_when_both_are_set_up_and_need_no_restart() {
        let root = tempfile::tempdir().unwrap();
        let config = config("");
        let (connections, providers) = open(&config, root.path()).await;
        let search = form(&[("url", "http://127.0.0.1:1"), ("api_key", "k")]);
        let said = connections.save("prowlarr", search).await.unwrap();
        assert!(said.contains("qBittorrent"), "{said}");
        assert!(providers.torrents.get().is_none());
        let client = form(&[("url", "http://127.0.0.1:2")]);
        connections.save("qbittorrent", client).await.unwrap();
        assert!(providers.torrents.get().is_some());
        connections.reset("prowlarr").await.unwrap();
        assert!(providers.torrents.get().is_none());
    }

    #[tokio::test]
    async fn without_a_password_others_cannot_change_them() {
        let root = tempfile::tempdir().unwrap();
        let mut config = config(FROM_ENV);
        config.listen = ([0, 0, 0, 0], 1).into();
        let (connections, _) = open(&config, root.path()).await;
        assert!(!connections.view().await.unwrap().can_change);
        assert!(connections.reset("slskd").await.is_err());
    }

    #[test]
    fn a_login_in_an_address_is_not_shown() {
        assert_eq!(without_login("http://a:b@host:1/x"), "http://host:1/x");
        assert!(check_address("ftp://host").is_err());
        assert!(check_address("http://a:b@host").is_err());
    }
}
