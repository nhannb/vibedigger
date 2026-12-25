//! Live, remix and other versions of a song, from SoulSync's
//! `core/text/title_match.py` and `core/matching_engine.py`.

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::canonical_combining_class;

use super::text::{casefold, is_word, pattern};

/// Words that say which version of a song this is.
const MARKERS: &[&str] = &[
    "acapella",
    "acoustic",
    "alt",
    "alternate",
    "alternative",
    "bonus",
    "bootleg",
    "broadcast",
    "cappella",
    "clean",
    "club",
    "cover",
    "covers",
    "demo",
    "demos",
    "directo",
    "dub",
    "duet",
    "dueto",
    "edit",
    "edition",
    "ep",
    "explicit",
    "extended",
    "extendida",
    "extendido",
    "fassung",
    "inst",
    "instrumental",
    "karaoke",
    "live",
    "mashup",
    "mix",
    "mixes",
    "mono",
    "nightcore",
    "orchestral",
    "piano",
    "radio",
    "recorded",
    "remaster",
    "remastered",
    "remix",
    "remixes",
    "reprise",
    "reverb",
    "rework",
    "rmx",
    "session",
    "sessions",
    "single",
    "size",
    "slowed",
    "sped",
    "spedup",
    "speedup",
    "stereo",
    "symphonic",
    "take",
    "unplugged",
    "ver",
    "versao",
    "version",
    "versione",
    "versions",
    "vip",
    "vivo",
    "vocal",
];
/// Words of a separate piece that shares its name with a song.
const OTHER_TRACK: &[&str] = &[
    "freestyle",
    "ii",
    "iii",
    "interlude",
    "intro",
    "iv",
    "medley",
    "outro",
    "part",
    "pt",
    "skit",
    "snippet",
    "vi",
    "vii",
    "viii",
    "vol",
];
/// Markers that can come before a place: "Live at Wembley".
const PERFORMED: &[&str] = &[
    "acoustic",
    "directo",
    "live",
    "recorded",
    "session",
    "sessions",
    "unplugged",
    "vivo",
];
const PLACE: &[&str] = &[
    "ao", "at", "aus", "desde", "em", "en", "from", "im", "in", "on",
];
/// Words that a version's name can also hold. They say nothing on their own.
const FILLERS: &[&str] = &[
    "a",
    "album",
    "an",
    "and",
    "anniversary",
    "de",
    "deluxe",
    "deutsche",
    "digital",
    "english",
    "espanol",
    "espanola",
    "expanded",
    "francais",
    "francaise",
    "full",
    "italiana",
    "italiano",
    "japanese",
    "korean",
    "la",
    "limited",
    "master",
    "new",
    "of",
    "official",
    "or",
    "original",
    "reissue",
    "special",
    "studio",
    "super",
    "the",
    "track",
    "ultra",
    "up",
    "with",
];
const CJK_VERSIONS: &[&str] = &[
    "live版",
    "アコースティック",
    "インスト",
    "インストゥルメンタル",
    "オフボーカル",
    "カラオケ",
    "バージョン",
    "ライブ",
    "ライヴ",
    "リミックス",
    "ヴァージョン",
    "伴奏",
    "伴奏版",
    "劇場版",
    "现场",
    "現場",
    "生演奏",
    "短縮版",
    "純音樂",
    "纯音乐",
    "노래방",
    "라이브",
    "리믹스",
    "반주",
    "인스트",
];

/// Whether what follows a dash names a version ("Remastered 2011", "Live at
/// Wembley") and not a title ("Radio Ga Ga").
pub fn is_version_tail(text: &str) -> bool {
    let folded: String = casefold(text)
        .nfkd()
        .filter(|&c| canonical_combining_class(c) == 0)
        .collect();
    let words: Vec<&str> = folded
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        .filter(|word| !word.is_empty())
        .collect();
    let Some(last) = words.last() else {
        let bare: String = casefold(text)
            .chars()
            .filter(|&c| is_word(c) && c != '_')
            .collect();
        return CJK_VERSIONS.contains(&bare.as_str());
    };
    let is_marker = |word: &str| MARKERS.contains(&word);
    let is_year = |word: &str| {
        word.len() == 4
            && (word.starts_with("19") || word.starts_with("20"))
            && word.bytes().all(|b| b.is_ascii_digit())
    };
    let is_filler = |word: &str| FILLERS.contains(&word) || is_year(word);
    if words.iter().any(|word| OTHER_TRACK.contains(word)) {
        return false;
    }
    if is_marker(last) {
        return true;
    }
    if words.iter().any(|word| is_marker(word))
        && words.iter().all(|word| is_marker(word) || is_filler(word))
    {
        return true;
    }
    (0..words.len())
        .filter(|&i| PLACE.contains(&words[i]))
        .any(|i| {
            let head = &words[..i];
            let is_known = |word: &str| is_marker(word) || PLACE.contains(&word) || is_filler(word);
            head.iter().any(|word| PERFORMED.contains(word))
                && head.iter().all(|word| is_known(word))
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    Original,
    RadioEdit,
    Slowed,
    SpedUp,
    Remix,
    Live,
    Acoustic,
    Instrumental,
    Clean,
    Extended,
    Demo,
}

impl Version {
    /// Reads it from a title or a file name. The explicit cut is the original.
    pub fn of(title: &str) -> Self {
        // The first match counts: a "radio edit" is no remix.
        static WORDS: LazyLock<Vec<(Version, Regex)>> = LazyLock::new(|| {
            let of = |version, words: &str| (version, pattern(words));
            vec![
                of(
                    Version::RadioEdit,
                    r"\bradio\s*edit\b|\bradio\s*version\b|\bclean\s*edit\b",
                ),
                of(Version::Slowed, r"\bslowed\b|\bdaycore\b"),
                of(
                    Version::SpedUp,
                    r"\bsped\s*up\b|\bspeed\s*up\b|\bnightcore\b",
                ),
                of(Version::Remix, r"\bremix\b|\brmx\b|\brework\b|\bedit\b"),
                of(
                    Version::Live,
                    r"\blive\b|\bconcert\b|\btour\b|\bperformance\b",
                ),
                of(
                    Version::Acoustic,
                    r"\bacoustic\b|\bunplugged\b|\bstripped\b",
                ),
                of(
                    Version::Instrumental,
                    r"\binstrumental\b|\bkaraoke\b|\bminus one\b",
                ),
                of(
                    Version::Clean,
                    r"\(clean\)|\[clean\]|[-–—]\s*clean\b|\bclean\s+version\b|\bcensored\b|\bedited\s+version\b",
                ),
                of(
                    Version::Extended,
                    r"\bextended\b|\bfull\s*version\b|\blong\s*version\b",
                ),
                of(Version::Demo, r"\bdemo\b|\broughcut\b|\bunreleased\b"),
            ]
        });
        let title = title.to_lowercase();
        let found = WORDS.iter().find(|(_, words)| words.is_match(&title));
        found.map_or(Self::Original, |(version, _)| *version)
    }

    /// For people.
    pub fn name(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::RadioEdit => "radio edit",
            Self::Slowed => "slowed",
            Self::SpedUp => "sped up",
            Self::Remix => "remix",
            Self::Live => "live",
            Self::Acoustic => "acoustic",
            Self::Instrumental => "instrumental",
            Self::Clean => "clean",
            Self::Extended => "extended",
            Self::Demo => "demo",
        }
    }
}
