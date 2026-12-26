//! Whether two tracks are the same song, so that it is downloaded only once.
//!
//! The order of the evidence is SoulSync's: ids first, then title, artist and
//! length. Its matcher gives a score, where this says yes, no or unclear.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use super::discography::name_key;
use super::text::pattern;

#[derive(Debug, Clone, Copy)]
pub struct Track<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub duration_ms: Option<u64>,
    pub recording_mbid: Option<&'a str>,
    pub isrc: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Same {
    Yes,
    No,
    /// Show it for review. Do not treat the two as one.
    Unclear,
}

/// Lengths this close are of one recording.
const SAME_LENGTH_MS: u64 = 3000;
/// Beyond this, equal titles are of different recordings.
const OTHER_LENGTH_MS: u64 = 10_000;

pub fn same_song(a: &Track<'_>, b: &Track<'_>) -> Same {
    if shares_id(a, b) {
        return Same::Yes;
    }
    by_description(a, b)
}

fn shares_id(a: &Track, b: &Track) -> bool {
    let shared = |a: Option<&str>, b: Option<&str>| {
        a.zip(b)
            .is_some_and(|(a, b)| !a.is_empty() && a.eq_ignore_ascii_case(b))
    };
    // Different ids prove nothing: one recording can have several.
    shared(a.recording_mbid, b.recording_mbid) || shared(a.isrc, b.isrc)
}

fn by_description(a: &Track, b: &Track) -> Same {
    if song_key(a.title) != song_key(b.title) {
        return Same::No;
    }
    let lengths = a.duration_ms.zip(b.duration_ms);
    let length = match lengths.map(|(a, b)| a.abs_diff(b)) {
        Some(0..=SAME_LENGTH_MS) => Same::Yes,
        Some(OTHER_LENGTH_MS..) => return Same::No,
        _ => Same::Unclear,
    };
    if main_artist(a.artist) == main_artist(b.artist) {
        length
    } else {
        Same::Unclear
    }
}

/// A catalogue match can suppress a download or move a file. Do not infer
/// identical performances from similar lengths after discarding guest credits.
/// A service can put the same guest on either the title or the artist.
pub fn same_recording(a: &Track<'_>, b: &Track<'_>) -> Same {
    if shares_id(a, b) {
        return Same::Yes;
    }
    let evidence = by_description(a, b);
    if evidence == Same::Yes && guests(a) != guests(b) {
        return Same::Unclear;
    }
    evidence
}

fn guests(track: &Track<'_>) -> Vec<String> {
    static GUEST: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)(?:[(\[]\s*(?:feat(?:uring)?|ft|with)|\s+(?:feat(?:uring)?|ft))\.?\s+([^()\[\]]+)",
        )
    });
    let mut names: Vec<_> = [track.title, track.artist]
        .into_iter()
        .flat_map(|s| GUEST.captures_iter(s))
        .map(|m| name_key(&m[1]))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// For each track, the position of the first one that is the same song.
pub fn group_songs(tracks: &[Track<'_>]) -> Vec<usize> {
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let mut by_title: HashMap<String, Vec<usize>> = HashMap::new();
    let mut firsts = Vec::with_capacity(tracks.len());
    for (i, track) in tracks.iter().enumerate() {
        let ids = [track.recording_mbid, track.isrc].map(|id| {
            let id = id.unwrap_or_default().to_ascii_uppercase();
            Some(id).filter(|id| !id.is_empty())
        });
        let titled = by_title.entry(song_key(track.title)).or_default();
        let known = ids.iter().flatten().find_map(|id| by_id.get(id).copied());
        // Only compared with the first, so that a row of songs, each a little
        // longer than the last, does not become one song.
        let first = known.or_else(|| {
            let mut firsts = titled.iter().copied();
            firsts.find(|&other| same_recording(&tracks[other], track) == Same::Yes)
        });
        let first = first.unwrap_or(i);
        if first == i {
            titled.push(i);
        }
        for id in ids.into_iter().flatten() {
            by_id.entry(id).or_insert(first);
        }
        firsts.push(first);
    }
    firsts
}

/// The title without what does not change the recording: guests, "explicit",
/// "remastered" and the like. "Live", "remix" and other versions stay.
pub fn song_key(title: &str) -> String {
    static NOISE: LazyLock<Regex> = LazyLock::new(|| {
        const WORDS: &str = r"(?:(?:feat|ft|featuring)\b[^()\[\]]*|explicit(?:\s+version)?|clean(?:\s+version)?|album\s+version|bonus\s+track|(?:\d{4}\s+)?(?:digital\s+)?remaster(?:ed)?(?:\s+version)?(?:\s+\d{4})?)";
        pattern(&format!(
            r"(?i)\s*[(\[]\s*(?:{WORDS}|with\s[^()\[\]]*)\s*[)\]]|\s+[-–—]\s+{WORDS}\s*$|\s+(?:feat|ft)\.?\s+[^()\[\]]*$"
        ))
    });
    let mut key = title.to_owned();
    loop {
        let shorter = NOISE.replace_all(&key, "").into_owned();
        if shorter == key {
            break;
        }
        key = shorter;
    }
    // A title such as "(Remastered)" is only noise.
    name_key(if key.trim().is_empty() { title } else { &key })
}

fn main_artist(credit: &str) -> String {
    name_key(&without_guests(credit))
}

/// "Air feat. Beck" is Air.
pub fn without_guests(credit: &str) -> String {
    static GUESTS: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)\s*[(\[]?\b(?:feat|ft|featuring)\b.*$"));
    GUESTS.replace(credit, "").into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HALO: Track<'_> = Track {
        title: "Halo",
        artist: "Beyoncé",
        duration_ms: Some(261_000),
        recording_mbid: None,
        isrc: None,
    };

    #[test]
    fn editions_of_a_song_are_the_same_and_versions_are_not() {
        for (title, same) in [
            ("Halo (Remastered 2016)", Same::Yes),
            ("Halo - 2016 Remaster", Same::Yes),
            ("HALO [Explicit]", Same::Yes),
            ("Halo (feat. Someone) - Album Version", Same::Yes),
            ("Halo ft. Someone", Same::Yes),
            ("Halo (Live)", Same::No),
            ("Halo - Live at Wembley", Same::No),
            ("Halo (Remix)", Same::No),
            ("Halo (Acoustic)", Same::No),
            ("Halo, Pt. 2", Same::No),
            ("Halo (with Someone)", Same::Yes),
            ("Halo - with strings", Same::No),
        ] {
            assert_eq!(same_song(&HALO, &Track { title, ..HALO }), same, "{title}");
        }
        assert_eq!(song_key("Lift"), "lift");
        assert_eq!(song_key("(Remastered)"), "(remastered)");
    }

    #[test]
    fn only_a_shared_id_can_override_conflicting_guests() {
        let solo = Track {
            isrc: Some("one"),
            ..HALO
        };
        let duet = Track {
            title: "Halo (with Guest)",
            isrc: Some("two"),
            ..HALO
        };
        let credited = Track {
            artist: "Beyoncé feat. Guest",
            ..HALO
        };
        assert_eq!(same_recording(&solo, &duet), Same::Unclear);
        assert_eq!(same_recording(&duet, &credited), Same::Yes);
        assert_eq!(
            same_recording(
                &duet,
                &Track {
                    title: "Halo (feat. Other)",
                    ..HALO
                }
            ),
            Same::Unclear
        );
        assert_eq!(
            same_recording(
                &solo,
                &Track {
                    isrc: Some("ONE"),
                    ..duet
                }
            ),
            Same::Yes
        );
        assert_eq!(group_songs(&[solo, duet, credited]), [0, 1, 1]);
        for title in [
            "Halo (Live)",
            "Halo (Acoustic)",
            "Halo (Remix)",
            "Halo (Instrumental)",
        ] {
            assert_eq!(same_recording(&solo, &Track { title, ..HALO }), Same::No);
        }
    }

    #[test]
    fn lengths_decide_and_unclear_ones_are_not_merged() {
        for (duration_ms, same) in [
            (Some(264_000), Same::Yes),
            (Some(264_001), Same::Unclear),
            (Some(271_000), Same::No),
            (None, Same::Unclear),
        ] {
            let other = Track {
                duration_ms,
                ..HALO
            };
            assert_eq!(same_song(&HALO, &other), same, "{duration_ms:?}");
        }
    }

    #[test]
    fn songs_are_grouped_around_the_first() {
        let long = |duration_ms| Track {
            duration_ms: Some(duration_ms),
            ..HALO
        };
        let with_isrc = Track {
            title: "Halo (Single Version)",
            isrc: Some("us1"),
            ..HALO
        };
        let same_isrc = Track {
            isrc: Some("US1"),
            ..long(263_000)
        };
        let tracks = [
            long(261_000),
            long(263_500),
            long(266_000),
            with_isrc,
            same_isrc,
        ];
        assert_eq!(group_songs(&tracks), [0, 0, 2, 3, 3]);
    }

    #[test]
    fn ids_win_and_artists_must_agree() {
        let mut a = Track {
            isrc: Some("USSM10804556"),
            ..HALO
        };
        let b = Track {
            title: "Halo (Main Version)",
            duration_ms: None,
            ..a
        };
        assert_eq!(same_song(&a, &b), Same::Yes);
        a.isrc = Some("other");
        assert_eq!(same_song(&a, &b), Same::No);
        let cover = Track {
            artist: "Ane Brun",
            ..HALO
        };
        assert_eq!(same_song(&HALO, &cover), Same::Unclear);
        let guest = Track {
            artist: "BEYONCÉ feat. Jay-Z",
            ..HALO
        };
        assert_eq!(same_song(&HALO, &guest), Same::Yes);
    }
}
