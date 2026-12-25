//! Whether a sound is the song that was wanted, from SoulSync's
//! `core/matching/audio_verification.py` and the helpers it uses.
//!
//! A fingerprint finds recordings. This compares what they are called with
//! what was wanted.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use super::credit;
use super::text::{is_space, pattern, ratio, strip};
use super::version::{Version, is_version_tail};

/// A fingerprint that matches less than this says nothing.
pub const TRUSTED_SCORE: f64 = 0.80;
const SAME_TITLE: f64 = 0.70;
const SAME_ARTIST: f64 = 0.60;
const OTHER_ARTIST: f64 = 0.30;

/// A recording that sounds like the file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recording {
    /// Its MusicBrainz id.
    pub id: String,
    pub title: String,
    pub artist: String,
    /// How well the sound matches, from 0 to 1.
    pub score: Option<f64>,
    pub seconds: Option<f64>,
    /// Its titles on other releases, and its other names.
    pub other_titles: Vec<String>,
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Wanted<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    /// The artist's other names, such as the one in their own script.
    pub artist_aliases: &'a [String],
    /// The length that the song should have.
    pub seconds: Option<f64>,
    /// The length that the file has.
    pub file_seconds: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// This is the song.
    Pass,
    /// Nobody can tell. Keep it, and say that it was not verified.
    Unsure,
    /// This is another song, or another version of it.
    Fail,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Judgement {
    pub verdict: Verdict,
    pub title_fit: f64,
    pub artist_fit: f64,
    /// The recording that was compared. Empty when there was none.
    pub title: String,
    pub artist: String,
    pub reason: String,
}

pub fn judge(wanted: &Wanted<'_>, recordings: &[Recording], score: f64) -> Judgement {
    let mut judgement = judge_names(wanted, recordings, score);
    if judgement.verdict == Verdict::Fail && lengths_contradict(recordings, wanted.file_seconds) {
        judgement.verdict = Verdict::Unsure;
        judgement.reason = "the recordings that sound like it have a very different length".into();
    }
    judgement
}

fn judge_names(wanted: &Wanted<'_>, recordings: &[Recording], score: f64) -> Judgement {
    let artist_fit = |actual: &str| artist_similarity(wanted.artist, actual, wanted.artist_aliases);
    let any_artist = readings(wanted.artist).0.is_empty();
    let version = Version::of(wanted.title);

    let Some((best, title_fit, best_artist_fit)) = closest(wanted, recordings, version) else {
        return Judgement {
            verdict: Verdict::Unsure,
            title_fit: 0.0,
            artist_fit: 0.0,
            title: String::new(),
            artist: String::new(),
            reason: "no known recording sounds like it".into(),
        };
    };
    let best_artist_fit = if any_artist { 1.0 } else { best_artist_fit };
    let shown = |name: &str| if name.is_empty() { "?" } else { name }.to_owned();
    let (title, artist) = (shown(&best.title), shown(&best.artist));
    let named = format!("“{title}” by {artist}");
    let answer = |verdict, reason: String| Judgement {
        verdict,
        title_fit,
        artist_fit: best_artist_fit,
        title: title.clone(),
        artist: artist.clone(),
        reason,
    };
    // Names in two scripts cannot be compared, so they prove nothing.
    let title_is_readable = !are_other_scripts(wanted.title, &title);
    let artist_is_readable = !are_other_scripts(wanted.artist, &artist);

    let other_name = under_another_title(wanted.title, recordings, version, score);
    if let Some((recording, other)) = other_name.filter(|(recording, _)| {
        // Within one script, another title by another artist is another song.
        any_artist
            || are_other_scripts(wanted.title, &recording.title)
            || are_other_scripts(wanted.artist, &recording.artist)
            || artist_fit(&recording.artist) >= SAME_ARTIST
    }) {
        return Judgement {
            verdict: Verdict::Pass,
            title_fit: similarity(wanted.title, other),
            artist_fit: if any_artist {
                1.0
            } else {
                similarity(wanted.artist, &recording.artist)
            },
            title: shown(&recording.title),
            artist: shown(&recording.artist),
            reason: format!("the same recording is also called “{other}”"),
        };
    }

    let same_title = title_fit >= SAME_TITLE;
    let same_artist = best_artist_fit >= SAME_ARTIST;
    let found = Version::of(&title);
    if version != found {
        // Live recordings are often listed without saying so.
        let is_live = matches!(
            (version, found),
            (Version::Live, Version::Original) | (Version::Original, Version::Live)
        );
        if !(is_live && score >= 0.85 && same_title && same_artist) {
            if same_title && same_artist && length_backs(wanted, best, found) {
                let reason = format!("it has the right length, but is listed as {named}");
                return answer(Verdict::Unsure, reason);
            }
            let (wanted, found) = (version.name(), found.name());
            let reason =
                format!("wanted the {wanted} version, but this is the {found} one: {named}");
            return answer(Verdict::Fail, reason);
        }
    }
    if same_title && same_artist {
        return answer(Verdict::Pass, format!("it sounds like {named}"));
    }

    if same_title {
        if let Some(other) = recordings
            .iter()
            .find(|r| artist_fit(&r.artist) >= SAME_ARTIST)
        {
            let reason = format!("it sounds like “{}” by {}", other.title, other.artist);
            return answer(Verdict::Pass, reason);
        }
        if !artist_is_readable {
            let reason = format!("the title fits, but the artist is in another script: {named}");
            return answer(Verdict::Unsure, reason);
        }
        if best_artist_fit >= OTHER_ARTIST {
            let reason = format!("the title fits, but the artist may be another one: {named}");
            return answer(Verdict::Unsure, reason);
        }
        let in_other_script = recordings.iter().any(|recording| {
            similarity(wanted.title, &recording.title) >= SAME_TITLE
                && are_other_scripts(wanted.artist, &recording.artist)
        });
        return if in_other_script {
            let reason = "the title fits, but the artist is in another script".into();
            answer(Verdict::Unsure, reason)
        } else {
            answer(
                Verdict::Fail,
                format!("another artist: it sounds like {named}"),
            )
        };
    }

    let fitting = recordings.iter().find(|recording| {
        Version::of(&recording.title) == version
            && similarity(wanted.title, &recording.title) >= SAME_TITLE
            && artist_fit(&recording.artist) >= SAME_ARTIST
    });
    if let Some(recording) = fitting {
        let reason = format!(
            "it sounds like “{}” by {}",
            recording.title, recording.artist
        );
        return answer(Verdict::Pass, reason);
    }
    let is_sure_sound = score >= 0.95 && same_artist;
    let is_foreign = !wanted.title.is_ascii() || !title.is_ascii();
    if (is_sure_sound && (is_foreign || title_fit >= 0.80))
        || (score >= TRUSTED_SCORE && same_artist && !artist_is_readable)
        || (!title_is_readable && (!artist_is_readable || same_artist))
    {
        let reason = format!("it may be the same song under another name: {named}");
        return answer(Verdict::Unsure, reason);
    }
    answer(
        Verdict::Fail,
        format!("another song: it sounds like {named}"),
    )
}

/// The recording whose names fit best, and how well they do.
fn closest<'a>(
    wanted: &Wanted<'_>,
    recordings: &'a [Recording],
    version: Version,
) -> Option<(&'a Recording, f64, f64)> {
    let mut best = None;
    let mut best_fit = (f64::NEG_INFINITY, false);
    for recording in recordings {
        let title = similarity(wanted.title, &recording.title);
        let artist = artist_similarity(wanted.artist, &recording.artist, wanted.artist_aliases);
        // The version only decides between equals.
        let is_version = Version::of(&recording.title) == version;
        let fit = (title * 0.6 + artist * 0.4, is_version);
        if fit > best_fit {
            best_fit = fit;
            best = Some((recording, title, artist));
        }
    }
    best
}

/// Finds the wanted title among the other titles of the recording that sounds
/// most like the file. Only one that is beyond doubt counts.
fn under_another_title<'a>(
    title: &str,
    recordings: &'a [Recording],
    version: Version,
    score: f64,
) -> Option<(&'a Recording, &'a str)> {
    let wanted = identity(title);
    if wanted.is_empty() || !score.is_finite() || score < TRUSTED_SCORE || is_ambiguous(recordings)
    {
        return None;
    }
    let finite = |recording: &Recording| recording.score.filter(|score| score.is_finite());
    let top = recordings.iter().filter_map(finite).reduce(f64::max);
    let likely: Vec<&Recording> = recordings
        .iter()
        .filter(|recording| top.is_none() || finite(recording) >= top)
        .collect();
    let songs: HashSet<_> = likely
        .iter()
        .map(|r| (&r.id, identity(&r.title), identity(&r.artist)))
        .collect();
    if songs.len() > 1 {
        return None;
    }
    let is_other_name = |recording: &Recording, other: &str| {
        let key = identity(other);
        key != identity(&recording.title) && Version::of(other) == version && key == wanted
    };
    let find = |titles: fn(&Recording) -> &Vec<String>| {
        likely
            .iter()
            .filter(|r| !r.title.trim().is_empty() && Version::of(&r.title) == version)
            .find_map(|&r| {
                let mut titles = titles(r).iter();
                let other = titles.find(|other| is_other_name(r, other))?;
                Some((r, other.as_str()))
            })
    };
    // Titles on releases are better evidence than names that people added.
    find(|r| &r.other_titles).or_else(|| find(|r| &r.aliases))
}

/// Whether the best matches are different songs, so that none can be named.
fn is_ambiguous(recordings: &[Recording]) -> bool {
    let titles: HashSet<String> = top_scored(recordings)
        .map(|recording| identity(&recording.title))
        .filter(|title| !title.is_empty())
        .collect();
    titles.len() > 1
}

/// The recordings with the best score, or all if none has one.
fn top_scored(recordings: &[Recording]) -> impl Iterator<Item = &Recording> {
    let scores = recordings.iter().filter_map(|recording| recording.score);
    // Not `f64::max`: like Python's, this passes over a score of NaN.
    let top = scores.reduce(|top, score| if score > top { score } else { top });
    recordings
        .iter()
        .filter(move |recording| top.is_none() || recording.score >= top)
}

/// The title as a key that keeps "(Live)", because that is another recording.
fn identity(title: &str) -> String {
    static MARKS: LazyLock<Regex> = LazyLock::new(|| pattern(r"[^\w\s]+"));
    let title = title.to_lowercase();
    one_space(&MARKS.replace_all(&title, " "))
}

/// Whether the file is as long as the wanted version, and the recording is
/// not, or does not say that it is a version.
fn length_backs(wanted: &Wanted<'_>, recording: &Recording, found: Version) -> bool {
    let known = |seconds: Option<f64>| seconds.filter(|&seconds| seconds > 0.0);
    let (Some(file), Some(song)) = (known(wanted.file_seconds), known(wanted.seconds)) else {
        return false;
    };
    let agrees = (file - song).abs() <= f64::max(3.0, 0.02 * file.max(song));
    agrees && (found == Version::Original || is_far_off(file, recording.seconds))
}

fn is_far_off(file: f64, seconds: Option<f64>) -> bool {
    seconds.is_some_and(|other| other > 0.0 && (other - file).abs() > f64::max(60.0, 0.35 * file))
}

/// Whether every best match has quite another length. Then the fingerprints
/// only collide.
fn lengths_contradict(recordings: &[Recording], file_seconds: Option<f64>) -> bool {
    let Some(file) = file_seconds.filter(|&seconds| seconds > 0.0) else {
        return false;
    };
    let mut known = top_scored(recordings)
        .filter(|recording| recording.seconds.is_some_and(|seconds| seconds > 0.0))
        .peekable();
    known.peek().is_some() && known.all(|recording| is_far_off(file, recording.seconds))
}

/// How alike two titles or names are, from 0 to 1, whatever is in brackets.
pub fn similarity(a: &str, b: &str) -> f64 {
    let both = |text: &str| {
        let (short, whole) = readings(text);
        let texts = [Some(short), whole].into_iter().flatten();
        texts.filter(|text| !text.is_empty()).collect::<Vec<_>>()
    };
    let (a, b) = (both(a), both(b));
    let pairs = a.iter().flat_map(|a| b.iter().map(move |b| ratio(a, b)));
    pairs.fold(0.0, f64::max)
}

/// A title for comparing, without brackets, guests and version.
pub fn normalize(title: &str) -> String {
    readings(title).0
}

/// The title for comparing, and the same with its version if one was cut off.
/// "Taylor Swift - Long Live" ends like a version and is none, so both count.
fn readings(text: &str) -> (String, Option<String>) {
    static EXTRAS: LazyLock<[Regex; 4]> = LazyLock::new(|| {
        [
            pattern(r"\s*\([^)]*\)"),
            pattern(r"\s*\[[^\]]*\]"),
            pattern(r"\s*<[^>]*>"),
            pattern(r"(?i)\s+(?:feat\.?|ft\.?|featuring)\s+.*$"),
        ]
    });
    let original = strip(&text.to_lowercase()).to_owned();
    let mut short = original.clone();
    for extra in EXTRAS.iter() {
        short = extra.replace_all(&short, "").into_owned();
    }
    let or = |text: String, other: &str| {
        if text.is_empty() {
            other.to_owned()
        } else {
            text
        }
    };
    if let Some((start, tail)) = version_tail(&short)
        && is_version_tail(tail)
    {
        let title = finish(short[..start].trim_end_matches(is_space));
        if !title.is_empty() {
            return (title, Some(finish(&short)));
        }
        // The whole title was in brackets.
        let base = match version_tail(&original) {
            Some((start, _)) => original[..start].trim_end_matches(is_space),
            None => &original,
        };
        return (
            or(finish(base), base),
            Some(or(finish(&original), &original)),
        );
    }
    let title = finish(&short);
    if title.is_empty() {
        (or(finish(&original), &original), None)
    } else {
        (title, None)
    }
}

/// What follows the last dash, or stands between two waves, and where that
/// starts.
fn version_tail(text: &str) -> Option<(usize, &str)> {
    static TAILS: LazyLock<[Regex; 2]> = LazyLock::new(|| {
        const DASH: &str = r"\-‐‑‒–—―−－";
        const WAVE: &str = "~〜～";
        [
            pattern(&format!(
                r"(?:\s[{DASH}]\s*|\s*[{DASH}]\s)([^{DASH}]+)(?:[{DASH}])?$"
            )),
            pattern(&format!(r"\s[{WAVE}]([^{WAVE}]+)[{WAVE}]\s*$")),
        ]
    });
    let found = TAILS.iter().find_map(|tail| tail.captures(text))?;
    Some((found.get(0)?.start(), found.get(1)?.as_str()))
}

fn finish(text: &str) -> String {
    static STEPS: LazyLock<[(Regex, &str); 3]> = LazyLock::new(|| {
        [
            (pattern(r"(?i)\s*-\s*from\s+.+$"), ""),
            // File names have "_" for what they cannot hold.
            (pattern(r"[\\/:_]+"), " "),
            (pattern(r"[^\w\s]"), ""),
        ]
    });
    let mut text = text.to_owned();
    for (step, with) in STEPS.iter() {
        text = step.replace_all(&text, *with).into_owned();
    }
    one_space(&text)
}

fn one_space(text: &str) -> String {
    let words = text.split(is_space).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join(" ")
}

/// How well a credit fits an artist. One of several names is enough, and so is
/// one of the artist's other names.
fn artist_similarity(wanted: &str, credit: &str, aliases: &[String]) -> f64 {
    let is_same = |name: &str| -> Result<f64, f64> {
        let whole = similarity(name, credit);
        if whole >= SAME_ARTIST {
            return Ok(whole);
        }
        let names = credit::names(credit, Some(name));
        let mut fits = names.iter().map(|one| similarity(name, one));
        match fits.find(|&fit| names.len() > 1 && fit >= SAME_ARTIST) {
            Some(fit) => Ok(fit),
            None => Err(whole),
        }
    };
    let mut best = match is_same(wanted) {
        Ok(fit) => return fit,
        Err(fit) => fit,
    };
    let aliases = aliases.iter().map(|alias| alias.trim());
    let aliases: Vec<&str> = aliases.filter(|alias| !alias.is_empty()).collect();
    for alias in &aliases {
        match is_same(alias) {
            Ok(fit) => return fit,
            Err(fit) => best = best.max(fit),
        }
    }
    if best < OTHER_ARTIST && !aliases.is_empty() {
        // Close to one of the names is not clearly somebody else.
        let names = credit::names(credit, None);
        let is_near = names.len() > 1
            && std::iter::once(wanted).chain(aliases).any(|own| {
                let mut fits = names.iter().map(|name| similarity(own, name));
                fits.any(|fit| fit >= OTHER_ARTIST)
            });
        if is_near {
            return OTHER_ARTIST;
        }
    }
    best
}

/// Whether one text is in Latin letters and the other is not, so that letters
/// cannot be compared.
fn are_other_scripts(a: &str, b: &str) -> bool {
    let is_other = |c: char| {
        matches!(c,
            '\u{370}'..='\u{52f}'
            | '\u{590}'..='\u{6ff}'
            | '\u{750}'..='\u{77f}'
            | '\u{e00}'..='\u{e7f}'
            | '\u{2e80}'..='\u{2eff}'
            | '\u{3040}'..='\u{30ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7af}'
            | '\u{f900}'..='\u{faff}'
            | '\u{ff66}'..='\u{ffdc}')
    };
    let has_latin = |text: &str| text.chars().any(|c| c.is_ascii_alphabetic());
    match (a.chars().any(is_other), b.chars().any(is_other)) {
        (true, false) => has_latin(b),
        (false, true) => has_latin(a),
        _ => false,
    }
}
