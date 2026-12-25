//! Which song of a release each file is, and what a name says when the tags
//! are silent.

use std::sync::LazyLock;

use regex::Regex;

use super::discography::name_key;
use super::search::wrong_length;
use super::songs::song_key;
use super::text::pattern;
use super::verify::similarity;
use crate::contracts::ReleaseSong;

/// A file, as far as it is known.
#[derive(Debug, Clone, Default)]
pub struct Heard {
    pub title: String,
    pub disc: Option<u32>,
    pub number: Option<u32>,
    pub duration_ms: Option<u64>,
}

/// Titles that are less alike are of different songs.
const ALIKE: f64 = 0.8;
/// Lengths this close speak for one recording.
const SAME_LENGTH_MS: u64 = 3000;

/// For each file, the position of the song that it is. No two files get the
/// same song.
pub fn assign(files: &[Heard], songs: &[ReleaseSong]) -> Vec<Option<usize>> {
    let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
    for (i, file) in files.iter().enumerate() {
        for (j, song) in songs.iter().enumerate() {
            pairs.extend(likeness(file, song).map(|likeness| (likeness, i, j)));
        }
    }
    // The surest first. Of two equal ones, the first in the list.
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut found = vec![None; files.len()];
    let mut taken = vec![false; songs.len()];
    for (_, i, j) in pairs {
        if found[i].is_none() && !taken[j] {
            found[i] = Some(j);
            taken[j] = true;
        }
    }
    found
}

/// The place of a song in what a search found, if it is there. Unlike in
/// [`assign`], the songs are of any artist.
pub fn find(song: &ReleaseSong, found: &[ReleaseSong]) -> Option<usize> {
    let wanted = Heard {
        title: song.title.clone(),
        duration_ms: song.duration_ms,
        ..Heard::default()
    };
    let places = found.iter().enumerate();
    let of_artist = places.filter(|(_, one)| similarity(&one.artist, &song.artist) >= ALIKE);
    let fitting = of_artist.filter_map(|(place, one)| Some((likeness(&wanted, one)?, place)));
    // Of two equal ones, the first.
    let best = fitting.reduce(|a, b| if b.0 > a.0 { b } else { a });
    best.map(|(_, place)| place)
}

/// How well the file fits the song, or nothing if it is another one.
fn likeness(file: &Heard, song: &ReleaseSong) -> Option<f64> {
    let seconds = |ms: Option<u64>| ms.and_then(|ms| u32::try_from((ms + 500) / 1000).ok());
    // The check would refuse it for that anyway.
    if wrong_length(seconds(song.duration_ms), seconds(file.duration_ms)).is_some() {
        return None;
    }
    let same_place = file.number == Some(song.number) && file.disc.unwrap_or(1) == song.disc;
    let lengths = file.duration_ms.zip(song.duration_ms);
    let same_length = lengths.is_some_and(|(a, b)| a.abs_diff(b) <= SAME_LENGTH_MS);
    let title = if song_key(&file.title) == song_key(&song.title) {
        1.0
    } else {
        // "Halo" and "Halo (Live)" are alike, but not the same.
        similarity(&file.title, &song.title).min(0.9)
    };
    // One title can be written in two scripts, so the rest can speak for it.
    let is_it = title >= ALIKE || (same_place && same_length);
    let bonus = |is: bool, worth: f64| if is { worth } else { 0.0 };
    is_it.then(|| title + bonus(same_place, 0.3) + bonus(same_length, 0.2))
}

/// How well the files fit the songs that they were given, all together.
pub fn closeness(files: &[Heard], songs: &[ReleaseSong], found: &[Option<usize>]) -> f64 {
    let pairs = files.iter().zip(found);
    let each = pairs.filter_map(|(file, &song)| likeness(file, songs.get(song?)?));
    each.sum()
}

/// How sure it is that the files are the release, from 0 to 100. The songs
/// count for most, then the album's and the artist's names.
pub fn sureness(closeness: f64, files: usize, album: f64, artist: Option<f64>) -> u8 {
    // A file fits at best by its title, place and length.
    let songs = closeness / (1.5 * files.max(1) as f64);
    let names = artist.map_or(album, |artist| f64::midpoint(album, artist));
    ((0.7 * songs + 0.3 * names).clamp(0.0, 1.0) * 100.0).round() as u8
}

/// Whether so many of the files fit that the release may be proposed.
pub fn is_likely(found: &[Option<usize>]) -> bool {
    let count = found.iter().flatten().count();
    count > 0 && count * 2 >= found.len()
}

/// The number in a folder such as "CD 2", "Disc 1 - Live" or "disk1".
pub fn disc_folder(name: &str) -> Option<u32> {
    static DISC: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)^(?:cd|dis[ck])[\s._-]*(\d{1,2})(?:\D.*)?$"));
    DISC.captures(name.trim())?.get(1)?.as_str().parse().ok()
}

/// An album's title without "CD 1" or "(Disc 2)" at its end.
pub fn without_disc(title: &str) -> &str {
    static DISC: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)[\s,:-]*[(\[]?\b(?:cd|dis[ck])[\s.]*\d{1,2}[)\]]?\s*$"));
    match DISC.find(title) {
        Some(found) if found.start() > 0 => &title[..found.start()],
        _ => title,
    }
}

/// The artist and title in a folder such as "Air/1998 - Moon Safari [FLAC]" or
/// "Air - Moon Safari (1998)".
pub fn read_folder(path: &str) -> (Option<String>, Option<String>) {
    static NOISE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?i)\s*\[[^\]]*\]|\s*\{[^}]*\}|\s*\((?:(?:19|20)\d\d|flac|mp3|web|cd|320)\)")
    });
    static YEAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:19|20)\d\d$"));
    let mut parts = path.rsplit('/').filter(|part| !part.is_empty());
    let Some(name) = parts.next() else {
        return (None, None);
    };
    let plain = NOISE.replace_all(name, "").replace('_', " ");
    let words: Vec<&str> = plain
        .split(" - ")
        .map(str::trim)
        .filter(|word| !word.is_empty() && !YEAR.is_match(word))
        .collect();
    let owned = |text: &str| Some(text.to_owned());
    match words.as_slice() {
        // The whole name is a year, as of Prince's 1999.
        [] => (parts.next().and_then(owned), owned(name)),
        [title] => (parts.next().and_then(owned), owned(title)),
        [artist, rest @ ..] => (owned(artist), Some(rest.join(" - "))),
    }
}

/// The disc, number and title in a name such as "1-02 - Air - Sexy Boy", without
/// the ending.
pub fn read_name(name: &str, artist: Option<&str>) -> Heard {
    static NUMBER: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^(?:(\d)[-.])?(\d{1,3})(?:[\s._-]+)(\S.*)$"));
    let plain = name.replace('_', " ");
    let number = |group: Option<regex::Match<'_>>| group?.as_str().parse().ok();
    let (disc, number, rest) = match NUMBER.captures(&plain) {
        Some(found) => (
            number(found.get(1)),
            number(found.get(2)),
            found.get(3).map_or("", |rest| rest.as_str()),
        ),
        None => (None, None, plain.as_str()),
    };
    let title = match rest.split_once(" - ") {
        Some((first, title)) if artist.is_some_and(|a| name_key(a) == name_key(first)) => title,
        _ => rest,
    };
    Heard {
        title: title.trim().to_owned(),
        disc,
        number,
        duration_ms: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_perfect_fit_is_certain_and_a_half_one_is_not() {
        assert_eq!(sureness(3.0, 2, 1.0, Some(1.0)), 100);
        assert_eq!(sureness(1.5, 2, 1.0, None), 65);
    }

    fn song(disc: u32, number: u32, title: &str, seconds: u64) -> ReleaseSong {
        ReleaseSong {
            disc,
            number,
            title: title.into(),
            artist: "Air".into(),
            duration_ms: Some(seconds * 1000),
            recording_mbid: None,
            isrc: None,
        }
    }

    fn heard(number: Option<u32>, title: &str, seconds: u64) -> Heard {
        Heard {
            title: title.into(),
            disc: None,
            number,
            duration_ms: Some(seconds * 1000),
        }
    }

    #[test]
    fn files_find_their_songs() {
        let songs = [
            song(1, 1, "La femme d'argent", 430),
            song(1, 2, "Sexy Boy", 298),
            song(1, 3, "All I Need", 268),
            song(2, 1, "Sexy Boy (Live)", 300),
        ];
        let files = [
            heard(None, "all i need", 268),
            // Only the place and the length say what this is.
            heard(Some(1), "銀の女", 431),
            heard(Some(2), "Sexy Boy (Remastered)", 298),
            heard(None, "Sexy Boy (Live)", 301),
            heard(None, "Kelly Watch the Stars", 225),
        ];
        let found = assign(&files, &songs);
        assert_eq!(found, [Some(2), Some(0), Some(1), Some(3), None]);
        assert!(is_likely(&found));
    }

    #[test]
    fn a_song_is_given_once_and_never_to_another_length() {
        let songs = [song(1, 1, "Sexy Boy", 298)];
        let files = [
            heard(None, "Sexy Boy", 290),
            heard(Some(1), "Sexy Boy", 298),
        ];
        assert_eq!(assign(&files, &songs), [None, Some(0)]);
        assert_eq!(assign(&[heard(Some(1), "Sexy Boy", 200)], &songs), [None]);
        assert!(!is_likely(&[None, None, Some(1)]));
        assert!(!is_likely(&[]));
    }

    #[test]
    fn folders_say_who_and_what() {
        for (path, artist, title) in [
            (
                "Air - Moon Safari (1998) [FLAC]",
                Some("Air"),
                "Moon Safari",
            ),
            ("Air/1998 - Moon Safari", Some("Air"), "Moon Safari"),
            ("Air - 1998 - Moon Safari", Some("Air"), "Moon Safari"),
            ("Air/Moon_Safari", Some("Air"), "Moon Safari"),
            ("Moon Safari", None, "Moon Safari"),
            ("Prince/1999", Some("Prince"), "1999"),
        ] {
            let (who, what) = read_folder(path);
            assert_eq!((who.as_deref(), what.as_deref()), (artist, Some(title)));
        }
        assert_eq!(read_folder(""), (None, None));
    }

    #[test]
    fn discs_and_numbers_are_read_from_names() {
        assert_eq!(disc_folder("CD2"), Some(2));
        assert_eq!(disc_folder("Disc 1 - Live"), Some(1));
        assert_eq!(disc_folder("Discovery"), None);
        assert_eq!(disc_folder("CD 1998 rip"), None);
        assert_eq!(without_disc("The Wall (Disc 2)"), "The Wall");
        assert_eq!(without_disc("The Wall CD1"), "The Wall");
        assert_eq!(without_disc("Disc 2"), "Disc 2");
        for (name, disc, number, title) in [
            ("02 Sexy Boy", None, Some(2), "Sexy Boy"),
            ("1-02 - Air - Sexy Boy", Some(1), Some(2), "Sexy Boy"),
            ("02_-_Sexy_Boy", None, Some(2), "Sexy Boy"),
            ("Air - Sexy Boy", None, None, "Sexy Boy"),
            ("Sexy Boy - Live", None, None, "Sexy Boy - Live"),
            ("99 Luftballons", None, Some(99), "Luftballons"),
        ] {
            let read = read_name(name, Some("Air"));
            assert_eq!(
                (read.disc, read.number, read.title.as_str()),
                (disc, number, title),
                "{name}"
            );
        }
    }
}
