//! Which releases an artist has, from SoulSync's `core/metadata/discography.py`,
//! `discography_gapfill.py` and `release_type.py`.

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;

use super::text::{casefold, is_space, pattern, strip};
use crate::contracts::Release;

/// A title for comparing: no case, no punctuation, single spaces. Brackets
/// stay, because they mark editions.
pub fn normalize_title(title: &str) -> String {
    static PUNCTUATION: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^\w\s()]"));
    let folded = casefold(title);
    let plain = PUNCTUATION.replace_all(&folded, " ");
    plain
        .split(is_space)
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The key under which the library stores an artist or album name.
///
/// Unlike [`normalize_title`] it is never empty for a name such as "!!!", and
/// it treats both ways of writing an accented letter as one.
pub fn name_key(name: &str) -> String {
    let composed: String = name.nfc().collect();
    let key = normalize_title(&composed);
    if key.is_empty() {
        casefold(composed.trim())
    } else {
        key
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReleaseKind {
    Album,
    Ep,
    Single,
    Compilation,
}

impl ReleaseKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Album => "album",
            Self::Ep => "ep",
            Self::Single => "single",
            Self::Compilation => "compilation",
        }
    }

    /// From MusicBrainz's primary and secondary release types. "Other" and
    /// "broadcast" are nearly always one-track releases, so they are singles.
    pub fn from_types<S: AsRef<str>>(primary: &str, secondary: &[S]) -> Self {
        let primary = primary.trim().to_lowercase();
        match primary.as_str() {
            "single" => Self::Single,
            "ep" => Self::Ep,
            "compilation" => Self::Compilation,
            _ if secondary
                .iter()
                .any(|s| s.as_ref().trim().to_lowercase() == "compilation") =>
            {
                Self::Compilation
            }
            "other" | "broadcast" => Self::Single,
            _ => Self::Album,
        }
    }

    /// From the number of songs and the length, by the rule stores use. Only
    /// for a source that did not say.
    pub fn from_shape(tracks: u32, total_ms: u64) -> Self {
        const LONG: u64 = 30 * 60 * 1000;
        match tracks {
            _ if total_ms >= LONG => Self::Album,
            1..=3 => Self::Single,
            4..=6 => Self::Ep,
            _ => Self::Album,
        }
    }

    /// From an iTunes title. Apple ends the title of its singles and EPs with
    /// " - Single" or " - EP", so any other title is an album's.
    pub fn from_itunes(title: &str, collection_type: &str, tracks: u32, total_ms: u64) -> Self {
        static SUFFIX: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s-\s(Single|EP)\b"));
        // Upper case only: a lower case "ep" is a word.
        static SAYS_EP: LazyLock<Regex> =
            LazyLock::new(|| pattern(r"(?:^|[\s(\[-])(?:EP|E\.P\.?)(?:$|[\s)\]:,.-])"));
        if collection_type.to_lowercase().contains("compilation") {
            Self::Compilation
        } else if let Some(suffix) = SUFFIX.captures(title) {
            if &suffix[1] == "Single" {
                Self::Single
            } else {
                Self::Ep
            }
        } else if SAYS_EP.is_match(title) {
            Self::Ep
        } else if title.is_empty() {
            Self::from_shape(tracks, total_ms)
        } else {
            Self::Album
        }
    }
}

/// An artist's releases as the page groups them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalogue {
    /// Compilations too.
    pub albums: Vec<Release>,
    pub eps: Vec<Release>,
    pub singles: Vec<Release>,
}

impl Catalogue {
    pub fn from_releases(releases: impl IntoIterator<Item = Release>) -> Self {
        let mut catalogue = Self::default();
        for release in releases {
            let group = match release.kind {
                ReleaseKind::Album | ReleaseKind::Compilation => &mut catalogue.albums,
                ReleaseKind::Ep => &mut catalogue.eps,
                ReleaseKind::Single => &mut catalogue.singles,
            };
            group.push(release);
        }
        catalogue
    }

    fn groups(&self) -> [&Vec<Release>; 3] {
        [&self.albums, &self.eps, &self.singles]
    }

    fn groups_mut(&mut self) -> [&mut Vec<Release>; 3] {
        [&mut self.albums, &mut self.eps, &mut self.singles]
    }

    /// The releases that other sources know and this one does not. A release
    /// that several of them know comes from the first.
    pub fn gaps(&self, others: &[Self]) -> Self {
        let mut held: Vec<(usize, &Release)> = Vec::new();
        for (group, releases) in self.groups().into_iter().enumerate() {
            held.extend(releases.iter().map(|release| (group, release)));
        }
        let mut gaps = Self::default();
        for other in others {
            for (group, releases) in other.groups().into_iter().enumerate() {
                for release in releases {
                    // The group only tells a single from the album named after
                    // it. Sources disagree about it too often to mean more.
                    let known = normalize_title(&release.title).is_empty()
                        || held.iter().any(|(held_group, one)| {
                            same_release(one, release)
                                && (*held_group == group || !clearly_other_size(one, release))
                        });
                    if !known {
                        held.push((group, release));
                        gaps.groups_mut()[group].push(release.clone());
                    }
                }
            }
        }
        gaps
    }
}

/// The year, if the date has a believable one.
pub fn release_year(release: &Release) -> Option<i32> {
    let date = release.date.as_deref()?;
    let year = date.get(..4)?.parse().ok()?;
    (1000..=3000).contains(&year).then_some(year)
}

/// Whether two sources mean the same release: one title, and years at most one
/// apart or unknown. In doubt it says no, and the page shows both.
pub fn same_release(a: &Release, b: &Release) -> bool {
    let title = normalize_title(&a.title);
    if title.is_empty() || title != normalize_title(&b.title) {
        return false;
    }
    match (release_year(a), release_year(b)) {
        (Some(a), Some(b)) => (a - b).abs() <= 1,
        _ => true,
    }
}

/// A title-track single and its album share a title and a year, but not a size.
pub fn clearly_other_size(a: &Release, b: &Release) -> bool {
    match (a.tracks.unwrap_or(0), b.tracks.unwrap_or(0)) {
        (0, _) | (_, 0) => false,
        (a, b) => a.min(b) <= 3 && a.max(b) >= 6,
    }
}

/// Newest first. Releases of one year keep their order.
pub fn sort_newest_first(releases: &mut [Release]) {
    releases.sort_by_key(|release| std::cmp::Reverse(leading_year(release)));
}

fn leading_year(release: &Release) -> i32 {
    first_four(release).parse().unwrap_or(0)
}

fn first_four(release: &Release) -> String {
    let date = release.date.as_deref().unwrap_or_default();
    date.chars().take(4).collect()
}

const VARIANT_WORDS: &str = "edition|editions|deluxe|remaster|remastered|explicit|clean|version|\
                             anniversary|collector|expanded|redux";

/// Keeps one card for the editions of one source that differ only by an ending
/// such as "(Deluxe Edition)" and came out in one year.
pub fn collapse_variants(releases: Vec<Release>) -> Vec<Release> {
    let mut kept: Vec<((String, String), Release)> = Vec::new();
    for release in releases {
        let cleaned = without_variant_endings(&release.title);
        // A title that is only an ending is compared as it is.
        let only_ending = cleaned.is_empty();
        let title = if only_ending {
            strip(&release.title).to_lowercase()
        } else {
            cleaned
        };
        let key = (title, first_four(&release));
        match kept.iter_mut().find(|(other, _)| *other == key) {
            None => kept.push((key, release)),
            Some((_, best)) => {
                if !only_ending && variant_score(&release) > variant_score(best) {
                    *best = release;
                }
            }
        }
    }
    kept.into_iter().map(|(_, release)| release).collect()
}

/// The position of the release whose title and cover stand for all of them.
pub fn best_card(releases: &[Release]) -> Option<usize> {
    // Of equals the first, as in `collapse_variants`.
    (0..releases.len())
        .rev()
        .max_by(|&a, &b| variant_score(&releases[a]).cmp(&variant_score(&releases[b])))
}

fn without_variant_endings(title: &str) -> String {
    static BRACKETS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"\s*[(\[][^()\[\]]*\b(?:{VARIANT_WORDS})\b[^()\[\]]*[)\]]\s*$"
        ))
    });
    static DASH: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\s*-\s*(?:explicit|clean|deluxe edition|single)\s*$"));
    static SPACES: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s+"));
    let mut cleaned = strip(title).to_lowercase();
    loop {
        let shorter = strip(&BRACKETS.replace(&cleaned, "")).to_owned();
        let shorter = strip(&DASH.replace(&shorter, "")).to_owned();
        if shorter == cleaned {
            return SPACES.replace_all(&cleaned, " ").into_owned();
        }
        cleaned = shorter;
    }
}

/// Higher is the better card: not a compilation, no variant ending, explicit
/// over unmarked over clean, more songs, later.
fn variant_score(release: &Release) -> (bool, bool, u8, u32, &str) {
    static VARIANT: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"[(\[][^)\]]*\b(?:{VARIANT_WORDS})\b[^)\]]*[)\]]\s*$"
        ))
    });
    let title = release.title.to_lowercase();
    let is_compilation = release.kind == ReleaseKind::Compilation
        || [
            "best of",
            "greatest hits",
            "collection",
            "anthology",
            "essential",
        ]
        .iter()
        .any(|word| title.contains(word));
    let wording = if title.contains("explicit") {
        2
    } else {
        u8::from(!title.contains("clean"))
    };
    (
        !is_compilation,
        !VARIANT.is_match(&title),
        wording,
        release.tracks.unwrap_or(0),
        release.date.as_deref().unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests {
    use super::name_key;

    #[test]
    fn name_keys_are_never_empty_and_ignore_how_accents_are_written() {
        assert_eq!(name_key("!!!"), "!!!");
        assert_eq!(name_key("AC/DC"), name_key("ac dc"));
        assert_eq!(name_key("Beyonce\u{301}"), name_key("BEYONCÉ"));
        assert_ne!(name_key("Geogaddi (Deluxe Edition)"), name_key("Geogaddi"));
    }
}
