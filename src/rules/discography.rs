//! Comparing releases, from SoulSync's `core/metadata/discography_gapfill.py`
//! and `release_type.py`.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use super::text::{SPACE, WORD, casefold};

/// A title for comparing: no case, no punctuation, single spaces. Brackets
/// stay, because they mark editions.
pub fn normalize_title(title: &str) -> String {
    #[expect(clippy::unwrap_used, reason = "the pattern is a constant")]
    static PUNCTUATION: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(&format!("[^{WORD}{SPACE}()]")).unwrap());
    let folded = casefold(title);
    let plain = PUNCTUATION.replace_all(&folded, " ");
    plain
        .split(super::text::is_space)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
