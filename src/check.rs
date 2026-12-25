//! The `check` command: is everything set up as the app needs it?

use std::fmt;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use crate::config::Config;
use crate::contracts::{ArtistRef, Outcome};
use crate::db::Db;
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
    if let (Ok(a), Ok(b)) = (fs::metadata(music), fs::metadata(downloads)) {
        findings.push(if a.dev() == b.dev() {
            good("music and downloads share one volume, so moves are instant".into())
        } else {
            Finding {
                verdict: Verdict::Warning,
                text: "music and downloads are on different volumes, so each import is a slow \
                       copy. Mount their common parent folder once instead"
                    .into(),
            }
        });
    }
    findings
}

/// Asks each metadata provider about an artist that all of them know.
pub async fn run_online(config: &Config) -> Vec<Finding> {
    let providers = match Providers::new(&config.metadata) {
        Ok(providers) => providers,
        Err(error) => return vec![bad(format!("metadata providers: {error}"))],
    };
    let mut findings = Vec::new();
    for provider in &providers.discographies {
        let name = provider.name();
        findings.push(match provider.search_artists("Radiohead").await {
            Outcome::Results(_) => good(format!("{name} answers")),
            Outcome::Empty => bad(format!("{name} answers, but does not know Radiohead")),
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
    if config.metadata.contact.is_none() {
        findings.push(Finding {
            verdict: Verdict::Warning,
            text: "no [metadata] contact is set. MusicBrainz asks for a web address or email, \
                   and may block an app without one"
                .into(),
        });
    }
    findings
}

/// For what the app can do without.
fn optional<T>(name: &str, answer: Outcome<T>) -> Finding {
    let text = match answer {
        Outcome::Results(_) => return good(format!("{name} answers")),
        Outcome::Empty => format!("{name} answers, but has nothing about Radiohead"),
        Outcome::AccessError(error) => format!("{name}: {error}"),
    };
    Finding {
        verdict: Verdict::Warning,
        text,
    }
}

fn folder(name: &str, path: &Path) -> Finding {
    match fs::read_dir(path) {
        Ok(_) => good(format!("{name} {}", path.display())),
        Err(error) => bad(format!("{name} {}: {error}", path.display())),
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
