//! The `check` command: is everything set up as the app needs it?

use std::fmt;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::config::Config;
use crate::connections::Connections;
use crate::contracts::{ArtistRef, Outcome, Period, ProviderError, Singing};
use crate::db::Db;
use crate::library::measure;
use crate::library::moves::Folders;
use crate::providers::Providers;

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Good,
    /// Works, but not as well as it could.
    Warning,
    Bad,
}

#[derive(Debug)]
pub struct Finding {
    pub verdict: Verdict,
    pub text: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mark = match self.verdict {
            Verdict::Good => "ok     ",
            Verdict::Warning => "warning",
            Verdict::Bad => "FAILED ",
        };
        write!(f, "{mark} {}", self.text)
    }
}

pub fn run(config: &Config) -> Vec<Finding> {
    let music = &config.library.music_dir;
    let downloads = &config.library.downloads_dir;
    let mut findings = vec![
        match Db::open(&config.database_file()) {
            Ok(_) => good(format!("database {}", config.database_file().display())),
            Err(error) => bad(error.to_string()),
        },
        folder("music folder", music),
        folder("downloads folder", downloads),
    ];
    let folders = Folders {
        music: music.clone(),
        downloads: downloads.clone(),
        import: config.library.import_dir.clone(),
    };
    findings.push(match folders.import_problem() {
        None => folder("import folder", &folders.import),
        // Only the Import page needs it.
        Some(problem) if !folders.import.exists() => good(format!("{problem}. It is optional")),
        Some(problem) => warning(problem),
    });
    if config.is_open_to_others() {
        findings.push(warning(format!(
            "there is no password, so anyone who can reach {} can use the app",
            config.listen
        )));
    }
    if let (Ok(a), Ok(b)) = (fs::metadata(music), fs::metadata(downloads)) {
        findings.push(if a.dev() == b.dev() {
            good("music and downloads share one volume, so moves are instant".into())
        } else {
            warning(
                "music and downloads are on different volumes, so each import is a slow \
                       copy. Mount their common parent folder once instead"
                    .into(),
            )
        });
    }
    findings
}

/// Without ffmpeg no download can be checked, so none is made.
pub async fn run_ffmpeg() -> Finding {
    match measure::check().await {
        Ok(()) => good("ffmpeg measures and fingerprints".into()),
        Err(error) => bad(format!("ffmpeg: {error}")),
    }
}

/// Asks each metadata provider about an artist that all of them know.
pub async fn run_online(config: &Config) -> Vec<Finding> {
    let providers = match Providers::new(config) {
        Ok(providers) => providers,
        Err(error) => return vec![bad(format!("metadata providers: {error}"))],
    };
    let mut findings = Vec::new();
    match connect(config, &providers).await {
        Ok(problems) => findings.extend(problems.into_iter().map(warning)),
        Err(error) => findings.push(bad(format!("download services: {error}"))),
    }
    for provider in &providers.discographies {
        let name = provider.name();
        findings.push(match provider.search_artists("Radiohead").await {
            Outcome::Results(_) => good(format!("{name} answers")),
            Outcome::Empty => bad(format!("{name} answers, but does not know Radiohead")),
            Outcome::AccessError(error) => bad(format!("{name}: {error}")),
        });
    }
    for provider in &providers.editions {
        let name = provider.name();
        let found = provider.search_albums("Pablo Honey", Some("Radiohead"));
        findings.push(match found.await {
            Outcome::Results(_) => good(format!("{name} answers")),
            Outcome::Empty => bad(format!("{name} answers, but does not know Pablo Honey")),
            Outcome::AccessError(error) => bad(format!("{name}: {error}")),
        });
    }
    // Radiohead's MusicBrainz id. Their links lead to the biographies.
    let mbid = "a74b1b7f-71a5-4011-9441-d0b5e4122711";
    let links = match providers.registry.look_up(mbid).await {
        Outcome::Results(record) => record.links,
        _ => Vec::new(),
    };
    for provider in &providers.biographers {
        findings.push(optional(
            provider.name(),
            provider.about(mbid, &links).await,
        ));
    }
    let radiohead = ArtistRef {
        name: "Radiohead".into(),
        mbid: Some(mbid.into()),
    };
    let similar = providers.similar.similar_to(&radiohead, 1).await;
    findings.push(optional(providers.similar.name(), similar));
    let creep = Singing {
        title: "Creep".into(),
        artist: "Radiohead".into(),
        album: "Pablo Honey".into(),
        duration_ms: 238_000,
    };
    for source in &providers.lyrics {
        findings.push(optional(source.name(), source.lyrics(&creep).await));
    }
    findings.extend(own_services(&providers).await);
    if config.metadata.contact.is_none() {
        findings.push(warning(
            "no [metadata] contact is set. MusicBrainz asks for a web address or email, \
                   and may block an app without one"
                .into(),
        ));
    }
    findings
}

/// Sets up the download services, with what the settings page saved. Answers
/// why one of them is off.
async fn connect(config: &Config, providers: &Providers) -> anyhow::Result<Vec<String>> {
    let db = Db::open(&config.database_file())?;
    let connections = Connections::new(config, db, providers);
    connections.start().await?;
    let services = connections.view().await?.services;
    Ok(services.into_iter().filter_map(|s| s.problem).collect())
}

/// The services that the user sets up. One that is not set up is no fault.
async fn own_services(providers: &Providers) -> Vec<Finding> {
    let say = |name: &str, answer: Result<(), ProviderError>| match answer {
        Ok(()) => good(format!("{name} answers")),
        Err(error) => bad(format!("{name}: {error}")),
    };
    let without = |section: &str, loss: &str| warning(format!("[{section}] is not set, so {loss}"));
    let mut findings = vec![
        match providers.sharing.get() {
            Some(service) => say(service.name(), service.check().await),
            None => match providers.torrents.get() {
                Some(_) => without("slskd", "songs come from torrents only"),
                None => without("slskd", "nothing can be downloaded"),
            },
        },
        match &providers.sounds {
            Some(service) => say(service.name(), service.check().await),
            None => without(
                "acoustid",
                "downloads are marked as unverified and no file is upgraded",
            ),
        },
        match &providers.media_server {
            Some(service) => say(service.name(), service.check().await),
            None => without("media_server", "no media server hears of new files"),
        },
        match &providers.history {
            Some(service) => match service.top_artists(Period::AllTime, 1).await {
                Outcome::Results(_) => good(format!("{} has your plays", service.name())),
                Outcome::Empty => {
                    warning(format!("{} has not counted your plays yet", service.name()))
                }
                Outcome::AccessError(error) => bad(format!("{}: {error}", service.name())),
            },
            None => good("suggestions start from the songs in your library".into()),
        },
    ];
    // Nobody needs them, so it is silent without.
    if let Some(torrents) = providers.torrents.get() {
        let (search, client) = (&torrents.search, &torrents.client);
        findings.push(say(search.name(), search.check().await));
        findings.push(match client.check().await {
            // The category's own folder comes with the first torrent.
            Ok(path) if path.is_dir() || has_parent(&path) => {
                good(format!("{} saves to {}", client.name(), path.display()))
            }
            Ok(path) => warning(format!(
                "{} saves to {}, which is not there. Check qbittorrent.path and .local_path",
                client.name(),
                path.display()
            )),
            Err(error) => bad(format!("{}: {error}", client.name())),
        });
    }
    findings
}

fn has_parent(path: &Path) -> bool {
    let parent = path.parent().filter(|parent| parent.parent().is_some());
    parent.is_some_and(Path::is_dir)
}

/// For what the app can do without.
fn optional<T>(name: &str, answer: Outcome<T>) -> Finding {
    let text = match answer {
        Outcome::Results(_) => return good(format!("{name} answers")),
        Outcome::Empty => format!("{name} answers, but has nothing about Radiohead"),
        Outcome::AccessError(error) => format!("{name}: {error}"),
    };
    warning(text)
}

fn folder(name: &str, path: &Path) -> Finding {
    match fs::read_dir(path) {
        Ok(_) => match can_write(path) {
            Ok(()) => good(format!("{name} {}", path.display())),
            Err(error) => warning(format!(
                "{name} {}: the app cannot write there, so it can neither import nor tidy: {error}",
                path.display()
            )),
        },
        Err(error) => bad(format!("{name} {}: {error}", path.display())),
    }
}

/// Writes a hidden file and removes it.
fn can_write(folder: &Path) -> std::io::Result<()> {
    let file = folder.join(format!(".vibedigger-check-{}", std::process::id()));
    fs::File::create_new(&file)?;
    fs::remove_file(&file)
}

fn warning(text: String) -> Finding {
    Finding {
        verdict: Verdict::Warning,
        text,
    }
}

fn good(text: String) -> Finding {
    Finding {
        verdict: Verdict::Good,
        text,
    }
}

fn bad(text: String) -> Finding {
    Finding {
        verdict: Verdict::Bad,
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_a_missing_folder_and_nothing_else() {
        let root = tempfile::tempdir().unwrap();
        let mut config = Config {
            data_dir: root.path().join("data"),
            ..Config::default()
        };
        config.library.music_dir = root.path().join("music");
        config.library.downloads_dir = root.path().join("downloads");
        fs::create_dir(&config.library.music_dir).unwrap();

        let failed = |config: &Config| -> Vec<String> {
            let found = run(config)
                .into_iter()
                .filter(|f| f.verdict != Verdict::Good);
            found.map(|f| f.text).collect()
        };
        let problems = failed(&config);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].starts_with("downloads folder"));

        fs::create_dir(&config.library.downloads_dir).unwrap();
        assert!(failed(&config).is_empty());
    }
}
