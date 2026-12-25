//! Which edition of an album to complete, and which edition the files came
//! from. From SoulSync's `core/edition_grouping.py` and
//! `core/metadata/canonical_version.py`.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use super::discography::{ReleaseKind, clearly_other_size, name_key, release_year};
use super::text::{pattern, ratio, strip};
use crate::contracts::Release;

/// The words that name an edition, longest first. A year only counts after a
/// bracket or a dash, so "1999 Remastered" keeps its title.
const EDITION_WORDS: [&str; 19] = [
    r"\b\d+(?:st|nd|rd|th)\s+anniversary\s+super\s+deluxe(?:\s+(?:edition|version))?\b",
    r"\b\d+(?:st|nd|rd|th)\s+anniversary(?:\s+(?:edition|version))?\b",
    r"\banniversary(?:\s+(?:edition|version))?\b",
    r"\bsuper\s+deluxe(?:\s+(?:edition|version))?\b",
    r"\bdeluxe(?:\s+(?:edition|version))?\b",
    r"\bexpanded(?:\s+(?:edition|version))?\b",
    r"(?P<keep>[(\[{]|\s[-–—])\s*\d{4}\s+remaster(?:ed)?(?:\s+(?:edition|version))?\b",
    r"\bremaster(?:ed)?(?:\s+\d{4})?(?:\s+(?:edition|version))?\b",
    r"\bspecial\s+edition\b",
    r"\bcollector'?s\s+edition\b",
    r"\bdefinitive(?:\s+edition)?\b",
    r"\blimited\s+edition\b",
    r"\bplatinum\s+edition\b",
    r"\btour\s+edition\b",
    r"\bbonus\s+tracks?(?:\s+edition|\s+version)?\b",
    r"\bbonus\s+(?:edition|version)\b",
    r"\bextended(?:\s+edition|\s+version)?\b",
    r"\bre-?issue(?:d)?\b",
    r"\bclean(?:\s+version)?\b|\bexplicit\b|\bedition\b",
];

/// What the editions of one album have in common: the title without edition
/// words. Other subtitles stay, so "Greatest Hits (Live)" is another album.
pub fn family_key(title: &str) -> String {
    static WORDS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        EDITION_WORDS
            .iter()
            .map(|words| pattern(&format!("(?i){words}")))
            .collect()
    });
    static EMPTY_BRACKETS: LazyLock<Regex> = LazyLock::new(|| pattern(r"\(\s*\)|\[\s*\]|\{\s*\}"));
    static LAST_DASH: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*[-–—]\s*$"));
    let mut key = title.to_owned();
    loop {
        let mut shorter = key.clone();
        for words in WORDS.iter() {
            let with = if words.captures_len() > 1 {
                "$keep "
            } else {
                " "
            };
            shorter = words.replace_all(&shorter, with).into_owned();
        }
        shorter = EMPTY_BRACKETS.replace_all(&shorter, " ").into_owned();
        if shorter == key {
            break;
        }
        key = shorter;
    }
    let key = single_spaced(&key);
    let key = strip(&LAST_DASH.replace(&key, "")).to_lowercase();
    if key.is_empty() {
        // An album that is really called "Deluxe".
        single_spaced(title).to_lowercase()
    } else {
        key
    }
}

fn single_spaced(text: &str) -> String {
    static SPACES: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s+"));
    strip(&SPACES.replace_all(text, " ")).to_owned()
}

/// Whether the title says that this is the censored copy.
fn is_clean(title: &str) -> bool {
    static CLEAN: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?i)[(\[]\s*(?:clean|edited|censored)(?:\s+(?:version|edit|edition))?\s*[)\]]")
    });
    CLEAN.is_match(title)
}

/// Whether the title names a later pressing, such as a remaster.
fn is_repressing(title: &str) -> bool {
    static WORDING: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)[(\[]\s*(?:clean|edited|censored|explicit)(?:\s+(?:version|edit|edition))?\s*[)\]]",
        )
    });
    let plain = single_spaced(&WORDING.replace_all(title, " ")).to_lowercase();
    !plain.is_empty() && family_key(&plain) != plain
}

/// The positions of the editions that are not a censored copy of another one.
pub fn without_clean_copies(editions: &[Release]) -> Vec<usize> {
    let has_unmarked = editions.iter().any(|e| !is_clean(&e.title));
    let explicit_sizes: Vec<u32> = editions
        .iter()
        .filter(|e| e.explicit == Some(true) && !is_clean(&e.title))
        .filter_map(|e| e.tracks.filter(|tracks| *tracks > 0))
        .collect();
    let kept: Vec<usize> = (0..editions.len())
        .filter(|&i| {
            let edition = &editions[i];
            if is_clean(&edition.title) {
                !has_unmarked
            } else {
                edition.explicit != Some(false)
                    || !explicit_sizes.contains(&edition.tracks.unwrap_or(0))
            }
        })
        .collect();
    if kept.is_empty() {
        (0..editions.len()).collect()
    } else {
        kept
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditionPreference {
    All,
    /// The original release.
    OneStandard,
    /// The edition with the most songs that is not a box set.
    OneComplete,
}

/// An edition with more than this many times the songs of the smallest one is
/// a box set. Of Nevermind's 13, 40, 70 and 75 songs, that leaves 40.
const BOX_SET: f64 = 4.5;

/// The positions of the editions to keep. The first listed wins a tie.
pub fn choose_editions(
    editions: &[Release],
    preference: EditionPreference,
    prefer_explicit: bool,
) -> Vec<usize> {
    let left = if prefer_explicit {
        without_clean_copies(editions)
    } else {
        (0..editions.len()).collect()
    };
    if left.len() <= 1 {
        return left;
    }
    let tracks = |i: usize| editions[i].tracks.unwrap_or(0);
    let is_plain = |i: usize| !(prefer_explicit && editions[i].explicit == Some(true));
    let chosen = match preference {
        EditionPreference::All => return left,
        EditionPreference::OneStandard => left.into_iter().min_by_key(|&i| {
            let date = editions[i].date.as_deref().filter(|date| !date.is_empty());
            (
                tracks(i),
                is_plain(i),
                is_repressing(&editions[i].title),
                date.unwrap_or("9999"),
            )
        }),
        EditionPreference::OneComplete => {
            let smallest = left.iter().map(|&i| tracks(i)).min().unwrap_or(0);
            left.into_iter()
                .filter(|&i| f64::from(tracks(i)) <= BOX_SET * f64::from(smallest))
                .min_by_key(|&i| (std::cmp::Reverse(tracks(i)), is_plain(i)))
        }
    };
    chosen.into_iter().collect()
}

/// Groups the positions of an artist's releases into albums with their editions.
///
/// SoulSync groups by type and [`family_key`]. This also keeps apart releases
/// that share one plain title and came out in other years, such as Weezer's
/// several albums called "Weezer". Fused, only one of them would be completed.
/// And it joins what two sources only wrote differently, see [`joined`].
pub fn families(releases: &[Release]) -> Vec<Vec<usize>> {
    let key = |release: &Release| {
        let kind = match release.kind {
            ReleaseKind::Compilation => ReleaseKind::Album,
            kind => kind,
        };
        let mut also = release.also.clone();
        also.retain(|word| word != "Compilation" && word != "Soundtrack");
        (kind, name_key(&family_key(&release.title)), also)
    };
    let mut groups = Vec::new();
    for (i, release) in releases.iter().enumerate() {
        let key = key(release);
        match groups.iter_mut().find(|(other, _)| *other == key) {
            None => groups.push((key, vec![i])),
            Some((_, group)) => group.push(i),
        }
    }
    let albums = groups
        .into_iter()
        .flat_map(|((_, title, _), group)| split_by_year(releases, &title, group))
        .collect();
    joined(releases, albums)
}

/// Joins the groups that are one album under two sources' ways of writing it:
/// "Crazy [Live]" and "Crazy (Live)", or a reissue that one source dates by
/// its first release and the other by its own.
fn joined(releases: &[Release], groups: Vec<Vec<usize>>) -> Vec<Vec<usize>> {
    let written: Vec<Written> = releases.iter().map(Written::new).collect();
    // How often each source has a title. Of Weezer's albums called "Weezer"
    // the number of songs says nothing.
    let mut albums: HashMap<(&str, &str), usize> = HashMap::new();
    for group in &groups {
        let names = group.iter().map(|&i| {
            let source = releases[i].source.as_str();
            (source, written[i].title.as_str())
        });
        for name in names.collect::<HashSet<_>>() {
            *albums.entry(name).or_default() += 1;
        }
    }
    let is_only = |i: usize| albums[&(releases[i].source.as_str(), written[i].title.as_str())] == 1;
    let is_one = |a: usize, b: usize| {
        let (one, other) = (&releases[a], &releases[b]);
        if one.source == other.source || clearly_other_size(one, other) {
            return false;
        }
        let same_size = one.tracks.is_some() && one.tracks == other.tracks;
        if one.kind != other.kind && !same_size && one.tracks.is_some() && other.tracks.is_some() {
            return false;
        }
        if written[a].title != written[b].title {
            // A guest or a composer that only one source names.
            return written[a].is_shorter(&written[b], same_date(one, other), near(one, other))
                || written[b].is_shorter(&written[a], same_date(one, other), near(one, other));
        }
        let is_long = one.tracks.is_some_and(|tracks| tracks >= LONG_ENOUGH);
        near(one, other) || (same_size && is_long && is_only(a) && is_only(b))
    };
    let mut albums: Vec<Vec<usize>> = Vec::new();
    for group in groups {
        let known = albums
            .iter_mut()
            .find(|album| album.iter().any(|&a| group.iter().any(|&b| is_one(a, b))));
        match known {
            Some(album) => album.extend(group),
            None => albums.push(group),
        }
    }
    albums
}

/// Whether two albums of one source and title are one that came out again. That
/// `songs` of the smaller one's `of` are also on the other one says so, whatever
/// the years. Of Weezer's albums called "Weezer", none share their songs.
pub fn is_reissue(a: &Release, b: &Release, songs: usize, of: usize) -> bool {
    let group = |release: &Release| match release.kind {
        ReleaseKind::Compilation => ReleaseKind::Album,
        kind => kind,
    };
    let title = |release: &Release| plain(&family_key(&release.title));
    // One song in five may be another recording.
    of > 0
        && songs * 5 >= of * 4
        && group(a) == group(b)
        && a.also == b.also
        && !clearly_other_size(a, b)
        && title(a) == title(b)
}

/// With this many songs, the same number of them is no coincidence.
const LONG_ENOUGH: u32 = 5;

/// A title without what sources write differently.
struct Written {
    title: String,
    /// Without the guests, if it names any.
    without_guests: Option<String>,
    /// Without the composer before the colon, if there is one.
    without_composer: Option<String>,
}

impl Written {
    fn new(release: &Release) -> Self {
        static GUESTS: LazyLock<Regex> =
            LazyLock::new(|| pattern(r"\s*[(\[](?:feat\.?|ft\.?|featuring|with)\s[^)\]]*[)\]]"));
        let family = family_key(&release.title);
        let without_guests = GUESTS.replace(&family, " ");
        let composer = family.split_once(": ").map(|(_, title)| plain(title));
        Self {
            title: plain(&family),
            without_guests: (without_guests != family).then(|| plain(&without_guests)),
            without_composer: composer,
        }
    }

    /// Whether this is the other title without its guests or its composer. A
    /// version with a guest is often a later recording, so the date must agree.
    fn is_shorter(&self, other: &Self, same_date: bool, near: bool) -> bool {
        (same_date && other.without_guests.as_ref() == Some(&self.title))
            || (near && other.without_composer.as_ref() == Some(&self.title))
    }
}

/// The words of a title that count: no punctuation, and not "the", "EP" or
/// "version", which sources add as they like.
fn plain(title: &str) -> String {
    let key = name_key(&title.replace(['(', ')', '[', ']'], " "));
    let words = key.split(' ');
    let words: Vec<&str> = words
        .filter(|word| !["the", "ep", "version"].contains(word))
        .collect();
    if words.is_empty() {
        key
    } else {
        words.join(" ")
    }
}

/// Years at most one apart, or unknown.
fn near(a: &Release, b: &Release) -> bool {
    match (release_year(a), release_year(b)) {
        (Some(a), Some(b)) => (a - b).abs() <= 1,
        _ => true,
    }
}

/// Within a week, or one year where a source knows no more. iTunes then says
/// the first of January.
fn same_date(a: &Release, b: &Release) -> bool {
    let is_vague = |date: &str| date.len() < 10 || date.ends_with("-01-01");
    let day = |date: &str| date.get(8..10).and_then(|day| day.parse::<u8>().ok());
    let (Some(a), Some(b)) = (a.date.as_deref(), b.date.as_deref()) else {
        return false;
    };
    if is_vague(a) || is_vague(b) {
        return a.get(..4) == b.get(..4);
    }
    match (day(a), day(b)) {
        (Some(one), Some(other)) => a.get(..7) == b.get(..7) && one.abs_diff(other) <= 7,
        _ => false,
    }
}

fn split_by_year(releases: &[Release], title: &str, group: Vec<usize>) -> Vec<Vec<usize>> {
    let same_year = |a: usize, b: usize| near(&releases[a], &releases[b]);
    let (plain, worded): (Vec<usize>, Vec<usize>) = group
        .iter()
        .partition(|&&i| name_key(&releases[i].title) == title);
    let mut albums: Vec<Vec<usize>> = Vec::new();
    for i in plain {
        match albums.iter_mut().find(|album| same_year(album[0], i)) {
            Some(album) => album.push(i),
            None => albums.push(vec![i]),
        }
    }
    if albums.len() <= 1 {
        return vec![group];
    }
    // Which of the albums a later deluxe edition belongs to is a guess, so it
    // stays apart unless the year says.
    let mut others = Vec::new();
    for i in worded {
        match albums.iter_mut().find(|album| same_year(album[0], i)) {
            Some(album) => album.push(i),
            None => others.push(i),
        }
    }
    if !others.is_empty() {
        albums.push(others);
    }
    albums
}

/// The position of the edition to complete. An edition of unknown size is only
/// chosen when all are unknown: it would otherwise pass for the smallest, and
/// make every other one a box set.
pub fn edition_to_complete(editions: &[Release]) -> Option<usize> {
    let known: Vec<usize> = (0..editions.len())
        .filter(|&i| editions[i].tracks.unwrap_or(0) > 0)
        .collect();
    if known.is_empty() {
        let best = choose_editions(editions, EditionPreference::OneComplete, true);
        return best.first().copied();
    }
    let candidates: Vec<Release> = known.iter().map(|&i| editions[i].clone()).collect();
    let best = choose_editions(&candidates, EditionPreference::OneComplete, true);
    best.first().map(|&i| known[i])
}

/// A song of an edition, or a file on disk, for [`Fit`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Song {
    pub title: String,
    pub duration_ms: Option<u64>,
}

/// How well an edition fits the files, each from 0 to 1. `None` means that one
/// side did not say.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub count: f64,
    pub length: Option<f64>,
    pub title: Option<f64>,
}

impl Fit {
    pub fn new(files: &[Song], edition: &[Song]) -> Self {
        if files.is_empty() || edition.is_empty() {
            return Self {
                count: 0.0,
                length: None,
                title: None,
            };
        }
        let larger = files.len().max(edition.len()) as f64;
        Self {
            count: 1.0 - (files.len().abs_diff(edition.len()) as f64 / larger).min(1.0),
            length: matching_lengths(files, edition).map(|n| n as f64 / larger),
            title: matching_titles(files, edition).map(|n| n as f64 / larger),
        }
    }

    pub fn score(&self) -> f64 {
        let parts = [
            (Some(self.count), 0.4),
            (self.length, 0.4),
            (self.title, 0.2),
        ];
        let known = parts
            .iter()
            .filter_map(|(fit, weight)| Some((*fit.as_ref()?, weight)));
        let (sum, weights) = known.fold((0.0, 0.0), |(sum, weights), (fit, weight)| {
            (sum + fit * weight, weights + weight)
        });
        sum / weights
    }
}

/// Lengths this close are of one song.
const LENGTH_TOLERANCE_MS: u64 = 3000;

fn matching_lengths(files: &[Song], edition: &[Song]) -> Option<usize> {
    let lengths = |songs: &[Song]| -> Vec<u64> {
        let known = songs.iter().filter_map(|song| song.duration_ms);
        known.filter(|ms| *ms > 0).collect()
    };
    let (files, mut left) = (lengths(files), lengths(edition));
    if files.is_empty() || left.is_empty() {
        return None;
    }
    let mut matched = 0;
    for file in files {
        // Each song of the edition can be used once.
        let nearest = (0..left.len())
            .filter(|&i| left[i].abs_diff(file) <= LENGTH_TOLERANCE_MS)
            .min_by_key(|&i| left[i].abs_diff(file));
        if let Some(i) = nearest {
            left.remove(i);
            matched += 1;
        }
    }
    Some(matched)
}

fn matching_titles(files: &[Song], edition: &[Song]) -> Option<usize> {
    static BRACKETS: LazyLock<Regex> = LazyLock::new(|| pattern(r"[(\[].*?[)\]]"));
    static OTHER: LazyLock<Regex> = LazyLock::new(|| pattern("[^a-z0-9 ]"));
    let titles = |songs: &[Song]| -> Vec<String> {
        let plain = songs.iter().map(|song| {
            let lower = song.title.to_lowercase();
            let plain = BRACKETS.replace_all(&lower, "");
            let plain = OTHER.replace_all(&plain, " ");
            plain.split_whitespace().collect::<Vec<_>>().join(" ")
        });
        plain.filter(|title| !title.is_empty()).collect()
    };
    let (files, edition) = (titles(files), titles(edition));
    if files.is_empty() || edition.is_empty() {
        return None;
    }
    let is_known = |file: &&String| {
        edition.contains(file) || edition.iter().any(|title| ratio(file, title) >= 0.85)
    };
    Some(files.iter().filter(is_known).count())
}

/// The edition that the files came from, and its score. Pass the editions in
/// order of source: the first wins a tie.
pub fn edition_of_files(files: &[Song], editions: &[Vec<Song>]) -> Option<(usize, f64)> {
    let mut best = None;
    let mut best_score = 0.0;
    for (i, edition) in editions.iter().enumerate() {
        let score = Fit::new(files, edition).score();
        if score > best_score + 1e-9 {
            best = Some(i);
            best_score = score;
        }
    }
    best.filter(|_| best_score >= 0.5).map(|i| (i, best_score))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(title: &str, year: &str, tracks: u32) -> Release {
        Release {
            source: "test".into(),
            id: String::new(),
            title: title.into(),
            kind: ReleaseKind::Album,
            date: Some(year.into()),
            tracks: Some(tracks),
            explicit: None,
            cover_url: None,
            also: Vec::new(),
        }
    }

    #[test]
    fn editions_form_one_family_and_albums_of_one_name_do_not() {
        let nevermind = [
            release("Nevermind", "1991", 13),
            release("Nevermind (Deluxe Edition)", "2011", 40),
            release("Nevermind (30th Anniversary Super Deluxe)", "2021", 70),
            release("Nevermind (Live)", "1991", 12),
        ];
        assert_eq!(families(&nevermind), [vec![0, 1, 2], vec![3]]);
        assert_eq!(edition_to_complete(&nevermind[..3]), Some(1));

        let weezer = [
            release("Weezer", "1994", 10),
            release("Weezer", "2001", 10),
            release("Weezer (Deluxe Edition)", "2004", 24),
            release("Weezer", "1995", 10),
        ];
        assert_eq!(families(&weezer), [vec![0, 3], vec![1], vec![2]]);
    }

    #[test]
    fn two_ways_of_writing_one_release_are_one() {
        let from = |source: &str, title: &str, date: &str, tracks: u32| {
            let mut release = release(title, date, tracks);
            release.source = source.into();
            release.tracks = Some(tracks).filter(|n| *n > 0);
            if tracks == 1 {
                release.kind = ReleaseKind::Single;
            }
            release
        };
        let same = |a: Release, b: Release| families(&[a, b]).len() == 1;
        // Real answers about Michael Bublé and Andrea Bocelli.
        for (a, b) in [
            (
                from("deezer", "Crazy (with Jon Batiste) (Live)", "2022-08-26", 1),
                from("itunes", "Crazy (with Jon Batiste) [Live]", "2022-08-26", 1),
            ),
            (
                from("deezer", "Vivo Por Ella", "2024-08-30", 1),
                from("itunes", "Vivo Por Ella (feat. KAROL G)", "2024-08-30", 1),
            ),
            (
                from("itunes", "Anh Đếch Cần Gì (feat. Vũ.)", "2018-11-14", 1),
                from("musicbrainz", "Anh Đếch Cần Gì", "2018-11-15", 1),
            ),
            (
                from("deezer", "Verdi: Aida", "2016-07-22", 33),
                from("musicbrainz", "Aida", "2016-07-22", 0),
            ),
            (
                from("deezer", "Sogno", "2015-02-09", 14),
                from("itunes", "Sogno", "1999-01-01", 14),
            ),
        ] {
            assert!(same(a.clone(), b.clone()), "{} | {}", a.title, b.title);
        }
        for (a, b) in [
            // A later version with a guest, and one of a single source.
            (
                from("deezer", "Spicy Margarita", "2024-03-01", 1),
                from(
                    "itunes",
                    "Spicy Margarita (feat. Maria Becerra)",
                    "2024-05-03",
                    1,
                ),
            ),
            (
                from("deezer", "Viaggio Italiano", "1997-10-06", 16),
                from("deezer", "Viaggio Italiano", "2008-02-01", 16),
            ),
            // The single and the album of one name.
            (
                from("deezer", "Higher", "2022-03-25", 13),
                from("itunes", "Higher", "2022-03-10", 1),
            ),
            (
                from("deezer", "White Christmas", "2012-12-12", 1),
                from("itunes", "White Christmas", "2019-11-01", 1),
            ),
        ] {
            assert!(!same(a.clone(), b.clone()), "{} | {}", a.title, b.title);
        }
        let weezer = [
            from("deezer", "Weezer", "1994", 10),
            from("deezer", "Weezer", "2001", 10),
            from("itunes", "Weezer", "2008", 10),
        ];
        assert_eq!(families(&weezer).len(), 3);
    }

    #[test]
    fn an_edition_of_unknown_size_does_not_decide() {
        let mut editions = [
            release("X", "2000", 0),
            release("X (Deluxe)", "2001", 16),
            release("X", "2000", 12),
        ];
        assert_eq!(edition_to_complete(&editions), Some(1));
        for edition in &mut editions {
            edition.tracks = None;
        }
        assert_eq!(edition_to_complete(&editions), Some(0));
        assert_eq!(edition_to_complete(&[]), None);
    }
}
