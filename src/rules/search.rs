//! What to search for on Soulseek, and which of the found files to take.
//!
//! A smaller matcher than SoulSync's (`core/matching_engine.py` and
//! `core/downloads/validation.py`), which covers many more sources.

use serde::{Deserialize, Serialize};

use super::credit;
use super::discography::{name_key, normalize_title};
use super::quality::{Quality, Target, is_known_no_better, may_replace};
use super::songs::song_key;
use super::verify::{normalize, similarity};
use super::version::Version;

/// Offers kept of one search, and refused ones that are shown.
pub const KEEP: usize = 50;
/// How alike the title and the file name must be.
const SAME_TITLE: f64 = 0.8;
const ALLOWED_SECONDS: u32 = 3;
/// For songs of more than ten minutes.
const ALLOWED_SECONDS_LONG: u32 = 5;
const LONG_SONG: u32 = 600;
/// A file can end in silence, or be tagged with a rounded length.
const ALLOWED_LONGER: u32 = 15;

/// A file that somebody shares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Offer {
    pub user: String,
    /// The full path on the other side, which also names it in a request.
    pub path: String,
    pub size: u64,
    /// As stated, not measured.
    pub quality: Quality,
    pub seconds: Option<u32>,
    pub is_locked: bool,
    pub has_free_slot: bool,
    pub queue: u64,
    /// In bytes a second.
    pub speed: u64,
}

/// The song to look for.
#[derive(Debug, Clone, PartialEq)]
pub struct Wish {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub seconds: Option<u32>,
    /// The file it has to better.
    pub existing: Option<Quality>,
}

/// An offer, and why it is of no use if so.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Judged {
    #[serde(flatten)]
    pub offer: Offer,
    pub refusal: Option<String>,
}

/// The texts to search for, one after another until one finds the song.
pub fn queries(wish: &Wish) -> Vec<String> {
    let artist = main_artist(&wish.artist);
    let title = plain(&wish.title);
    let bare = plain(&song_key(&title));
    let artist = plain(&artist);
    let mut queries: Vec<String> = Vec::new();
    for (a, b) in [(&artist, &title), (&artist, &bare)] {
        queries.push(format!("{a} {b}"));
    }
    if !wish.album.is_empty() {
        queries.push(format!("{artist} {}", plain(&wish.album)));
    }
    let mut unique: Vec<String> = Vec::new();
    for query in queries {
        let query = query.trim().to_owned();
        if !query.is_empty() && !unique.contains(&query) {
            unique.push(query);
        }
    }
    unique
}

/// Without marks, which the search takes literally: "-word" leaves files out.
pub(super) fn plain(text: &str) -> String {
    let words: String = text
        .chars()
        .filter(|c| !matches!(c, '\'' | '’' | '`'))
        .map(|c| if super::text::is_word(c) { c } else { ' ' })
        .collect();
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn main_artist(artist: &str) -> String {
    let names = credit::names(artist, None);
    names.into_iter().next().unwrap_or_else(|| artist.into())
}

/// Sorts the offers, the best first, and then the refused ones.
pub fn rank(wish: &Wish, offers: Vec<Offer>, targets: &[Target]) -> Vec<Judged> {
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    for offer in offers {
        match refusal(wish, &offer, targets) {
            None => good.push(offer),
            Some((near, reason)) => bad.push((near, offer, reason)),
        }
    }
    good.sort_by(|a, b| {
        let rank = |offer: &Offer| offer.quality.rank(targets);
        rank(a)
            .cmp(&rank(b))
            .then(b.has_free_slot.cmp(&a.has_free_slot))
            .then(a.queue.cmp(&b.queue))
            .then(b.speed.cmp(&a.speed))
    });
    good.truncate(KEEP);
    // Those that failed late in the row of checks are the interesting ones.
    bad.sort_by_key(|(near, ..)| std::cmp::Reverse(*near));
    bad.truncate(KEEP);
    let good = good.into_iter().map(|offer| Judged {
        offer,
        refusal: None,
    });
    let bad = bad.into_iter().map(|(_, offer, reason)| Judged {
        offer,
        refusal: Some(reason),
    });
    good.chain(bad).collect()
}

/// Why this offer is of no use, and how many checks it passed before that.
fn refusal(wish: &Wish, offer: &Offer, targets: &[Target]) -> Option<(u8, String)> {
    let mut parts: Vec<&str> = offer.path.split(['\\', '/']).collect();
    let file = parts.pop().unwrap_or_default();
    let name = file.rsplit_once('.').map_or(file, |(name, _)| name);
    let folders = parts;
    let artist = main_artist(&wish.artist);
    if !has_artist(&artist, &wish.artist, name, &folders) {
        return Some((0, "Another artist".into()));
    }
    let version = other_version(wish, name, &folders);
    let another = |version: Version| Some((2, format!("Another version: {}", version.name())));
    if !has_title(wish, &artist, name) {
        // "Song (Remix)" is another title too, but this says it better.
        let is_near = name
            .split(" - ")
            .any(|part| similarity(without_number(part), &wish.title) >= SAME_TITLE);
        return match version {
            Some(version) if is_near => another(version),
            _ => Some((1, "Another title".into())),
        };
    }
    if let Some(version) = version {
        return another(version);
    }
    let is_wanted_format = targets.is_empty()
        || targets.iter().any(|target| {
            let format = target.format.as_deref();
            format.is_none_or(|format| format.eq_ignore_ascii_case(&offer.quality.format))
        });
    if !is_wanted_format {
        let format = offer.quality.format.to_uppercase();
        return Some((3, format!("{format} files are not wanted")));
    }
    if let Some(reason) = wrong_length(wish.seconds, offer.seconds) {
        return Some((4, reason));
    }
    if let Some(existing) = &wish.existing
        && (is_known_no_better(existing, &offer.quality, targets)
            || !may_replace(existing, &offer.quality, targets))
    {
        return Some((5, format!("No better than your {}", existing.label())));
    }
    offer
        .is_locked
        .then(|| (6, "Locked: only shared with some people".into()))
}

/// Whether a length is too far off, and how to say so.
pub fn wrong_length(wanted: Option<u32>, found: Option<u32>) -> Option<String> {
    let (wanted, found) = (wanted.filter(|&s| s > 0)?, found.filter(|&s| s > 0)?);
    let allowed = if wanted > LONG_SONG {
        ALLOWED_SECONDS_LONG
    } else {
        ALLOWED_SECONDS
    };
    let time = |seconds: u32| format!("{}:{:02}", seconds / 60, seconds % 60);
    let is_fine = found + allowed >= wanted && found <= wanted + ALLOWED_LONGER;
    (!is_fine).then(|| {
        let (wanted, found) = (time(wanted), time(found));
        format!("Wrong length: {found} and not {wanted}")
    })
}

/// The words, in order and whole: "Sia" is not in "Enthusiastic".
pub(super) fn holds(text: &str, words: &str) -> bool {
    !words.is_empty() && format!(" {text} ").contains(&format!(" {words} "))
}

pub(super) fn key(text: &str) -> String {
    let spaced = text.replace(['_', '(', ')', '[', ']'], " ");
    // "D'Angelo" is written "DAngelo" and "D Angelo" as well.
    normalize_title(&name_key(&spaced.replace(['\'', '’', '`'], "")))
}

/// The artist's whole name must be in one folder's name or in the file's.
fn has_artist(artist: &str, credit: &str, name: &str, folders: &[&str]) -> bool {
    let wanted = [key(artist), key(credit)];
    let places = folders.iter().copied().chain([name]).map(key);
    let without_the = |text: &str| text.strip_prefix("the ").unwrap_or(text).to_owned();
    { places }.any(|place| {
        wanted
            .iter()
            .any(|artist| holds(&place, artist) || holds(&place, &without_the(artist)))
    })
}

/// Whether the file is named after the song. It can also name the artist, the
/// album and the track number, in any order.
fn has_title(wish: &Wish, artist: &str, name: &str) -> bool {
    let title = key(&song_key(&wish.title));
    let whole = key(name);
    let mut readings = vec![whole.clone()];
    for part in name.replace('_', " ").split(" - ") {
        readings.push(key(&song_key(part)));
    }
    let mut rest = format!(" {} ", key(&song_key(name)));
    for known in [key(&wish.artist), key(artist), key(&wish.album)] {
        // An album can be named after the song.
        if !known.is_empty() && !holds(&known, &title) && !holds(&title, &known) {
            rest = rest.replacen(&format!(" {known} "), " ", 1);
        }
    }
    readings.push(rest.trim().to_owned());
    readings.iter().any(|reading| {
        let bare = without_number(reading);
        reading == &title || bare == title || similarity(bare, &title) >= SAME_TITLE
    })
}

/// Drops the track number at the start: "03", "1 03" or "A2".
fn without_number(text: &str) -> &str {
    let mut rest = text;
    for _ in 0..2 {
        let Some((first, after)) = rest.split_once(' ') else {
            break;
        };
        let is_number = first.len() <= 3
            && first.ends_with(|c: char| c.is_ascii_digit())
            && first.chars().skip(1).all(|c| c.is_ascii_digit());
        if !is_number {
            break;
        }
        rest = after;
    }
    rest
}

/// The version that the file or its folder names, if it is not the wanted one.
pub(super) fn other_version(wish: &Wish, name: &str, folders: &[&str]) -> Option<Version> {
    let wanted = [title_version(&wish.title), Version::of(&wish.album)];
    let folder = folders.last().copied().unwrap_or_default();
    [name, folder].into_iter().find_map(|text| {
        let mut text = text.replace('_', " ").to_lowercase();
        // What belongs to the song's own names says nothing: "Live Forever".
        for own in [&wish.title, &wish.album] {
            if !own.is_empty() {
                text = text.replacen(&own.to_lowercase(), " ", 1);
            }
        }
        let version = Version::of(&text);
        (version != Version::Original && !wanted.contains(&version)).then_some(version)
    })
}

/// The version that a title states next to the song's name.
fn title_version(title: &str) -> Version {
    let version = Version::of(title);
    if Version::of(&normalize(title)) == version {
        Version::Original
    } else {
        version
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::quality::default_targets;

    fn wish(artist: &str, title: &str, album: &str, seconds: u32) -> Wish {
        Wish {
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            seconds: Some(seconds),
            existing: None,
        }
    }

    fn offer(path: &str) -> Offer {
        let format = path.rsplit('.').next().unwrap_or_default().to_owned();
        Offer {
            user: "someone".into(),
            path: path.into(),
            size: 1,
            quality: Quality {
                bitrate: (format == "mp3").then_some(320),
                format,
                sample_rate: None,
                bit_depth: None,
            },
            seconds: None,
            is_locked: false,
            has_free_slot: true,
            queue: 0,
            speed: 1,
        }
    }

    fn refused(wish: &Wish, path: &str) -> Option<String> {
        rank(wish, vec![offer(path)], &default_targets())
            .remove(0)
            .refusal
    }

    #[test]
    fn searches_get_wider() {
        let wish = wish(
            "Sigur Rós",
            "Don't Panic! (feat. Air)",
            "Moon - Safari",
            200,
        );
        assert_eq!(
            queries(&wish),
            [
                "Sigur Rós Dont Panic feat Air",
                "Sigur Rós dont panic",
                "Sigur Rós Moon Safari"
            ]
        );
    }

    #[test]
    fn finds_the_song_under_the_names_people_give_it() {
        let sexy_boy = wish("Air", "Sexy Boy", "Moon Safari", 298);
        for path in [
            r"@@abc\Music\Air\1998 - Moon Safari\02 - Sexy Boy.flac",
            r"Music\Air - Moon Safari\02. Air - Sexy Boy.mp3",
            r"Music\Moon Safari\Air_-_Sexy_Boy.flac",
            r"x\Air\Moon Safari (Deluxe)\1-02 Sexy Boy (2008 Remaster).flac",
            r"x\Air\Air - Moon Safari - 02 - Sexy Boy.flac",
        ] {
            assert_eq!(refused(&sexy_boy, path), None, "{path}");
        }
        for (path, reason) in [
            (r"Music\Airborne\Sexy Boy.flac", "Another artist"),
            (r"Air\Moon Safari\03 - All I Need.flac", "Another title"),
            (
                r"Air\Moon Safari\02 - Sexy Boy (Beck Remix).flac",
                "Another version: remix",
            ),
            (
                r"Air\Live at the BBC\02 - Sexy Boy.flac",
                "Another version: live",
            ),
            (
                r"Air\Moon Safari\02 - Sexy Boy.ogg",
                "OGG files are not wanted",
            ),
        ] {
            assert_eq!(refused(&sexy_boy, path).as_deref(), Some(reason), "{path}");
        }
        let sia = wish("Sia", "Alive", "This Is Acting", 263);
        let path = r"Enthusiastic\Alive.flac";
        assert_eq!(refused(&sia, path).as_deref(), Some("Another artist"));
    }

    #[test]
    fn a_version_is_fine_where_it_is_wanted() {
        let live = wish("Air", "Sexy Boy (Live)", "Sessions", 300);
        assert_eq!(refused(&live, r"Air\Live\Sexy Boy (Live).flac"), None);
        let album = wish("Nirvana", "Polly", "MTV Unplugged in New York", 196);
        let path = r"Nirvana\MTV Unplugged in New York\05 Polly.flac";
        assert_eq!(refused(&album, path), None);
        let forever = wish("Oasis", "Live Forever", "Definitely Maybe", 276);
        let path = r"Oasis\Definitely Maybe\03 - Live Forever.flac";
        assert_eq!(refused(&forever, path), None);
        let path = r"Oasis\Definitely Maybe\03 - Live Forever (Live).flac";
        assert!(refused(&forever, path).is_some());
    }

    #[test]
    fn a_known_wrong_length_is_refused() {
        for (wanted, found, is_fine) in [
            (200, 197, true),
            (200, 196, false),
            (200, 215, true),
            (200, 216, false),
            (700, 695, true),
            (700, 694, false),
        ] {
            let reason = wrong_length(Some(wanted), Some(found));
            assert_eq!(reason.is_none(), is_fine, "{wanted} {found} {reason:?}");
        }
        assert_eq!(wrong_length(None, Some(9)), None);
    }

    #[test]
    fn the_best_quality_comes_first_then_the_fastest_way_to_it() {
        let song = wish("Air", "Sexy Boy", "Moon Safari", 298);
        let named = |user: &str, ending: &str, has_free_slot, queue, speed| Offer {
            user: user.into(),
            has_free_slot,
            queue,
            speed,
            ..offer(&format!(r"Air\Sexy Boy.{ending}"))
        };
        let mut locked = named("locked", "flac", true, 0, 99);
        locked.is_locked = true;
        let offers = vec![
            named("mp3", "mp3", true, 0, 99),
            locked,
            named("busy", "flac", false, 9, 99),
            named("slow", "flac", true, 0, 1),
            named("fast", "flac", true, 0, 5),
        ];
        let ranked = rank(&song, offers, &default_targets());
        let users: Vec<&str> = ranked.iter().map(|one| one.offer.user.as_str()).collect();
        assert_eq!(users, ["fast", "slow", "busy", "mp3", "locked"]);
        assert_eq!(ranked.iter().filter(|one| one.refusal.is_some()).count(), 1);
    }

    #[test]
    fn an_upgrade_has_to_be_better() {
        let mut song = wish("Air", "Sexy Boy", "Moon Safari", 298);
        song.existing = Some(offer("x.mp3").quality);
        assert!(refused(&song, r"Air\Sexy Boy.mp3").is_some());
        assert_eq!(refused(&song, r"Air\Sexy Boy.flac"), None);
    }
}
