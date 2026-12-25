//! Which torrent to take for an album, and which file in it is the song.

use std::sync::LazyLock;

use regex::Regex;

use super::quality::{Quality, Target};
use super::search::{Judged, Offer, Wish, holds, key, main_artist, other_version, plain, rank};
use super::text::pattern;
use crate::contracts::{TorrentFile, TorrentOffer};

/// No album is smaller, and beyond the other a torrent is a whole collection.
const SMALLEST: u64 = 1_000_000;
const LARGEST: u64 = 20_000_000_000;
/// How far a bitrate that is worked out from the size can be off. Covers and
/// tags make a file larger.
const BITRATES: [u32; 7] = [320, 256, 224, 192, 160, 128, 96];

/// An album's title without "(Deluxe Edition)" or "[Remastered]" at its end.
fn bare(album: &str) -> &str {
    static ENDING: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\s*(?:\([^()]*\)|\[[^\[\]]*\])\s*$"));
    let mut title = album.trim();
    while let Some(found) = ENDING.find(title) {
        if found.start() == 0 {
            break;
        }
        title = &title[..found.start()];
    }
    title
}

/// What to search for: the artist and the album.
pub fn query(artist: &str, album: &str) -> String {
    format!("{} {}", plain(&main_artist(artist)), plain(bare(album)))
}

/// What a torrent's title says about the files in it.
fn stated_quality(title: &str) -> Option<Quality> {
    static LOSSLESS: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\b(?:flac|lossless)\b"));
    static OTHER: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\b(alac|mp3|aac|ogg|opus)\b"));
    static BITRATE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)\b(320|256|192|128|v0|v2)\s*(?:k|kbps|kb/s|cbr|vbr)?\b"));
    static FINE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\b24[\s-]?bits?\b|\b24[-/]\d"));
    let quality = |format: &str, bitrate, bit_depth| {
        Some(Quality {
            format: format.into(),
            bitrate,
            sample_rate: None,
            bit_depth,
        })
    };
    if LOSSLESS.is_match(title) {
        let depth = if FINE.is_match(title) { 24 } else { 16 };
        return quality("flac", None, Some(depth));
    }
    let bitrate = BITRATE.captures(title).and_then(|found| {
        let text = found.get(1)?.as_str().to_lowercase();
        Some(match text.as_str() {
            "v0" => 245,
            "v2" => 190,
            number => number.parse().ok()?,
        })
    });
    match OTHER.captures(title).and_then(|found| found.get(1)) {
        Some(format) => quality(&format.as_str().to_lowercase(), bitrate, None),
        None => bitrate.and_then(|_| quality("mp3", bitrate, None)),
    }
}

fn is_wanted(format: &str, targets: &[Target]) -> bool {
    targets.is_empty()
        || targets.iter().any(|target| {
            let wanted = target.format.as_deref();
            wanted.is_none_or(|wanted| wanted.eq_ignore_ascii_case(format))
        })
}

/// A torrent, with what its title says.
#[derive(Debug, Clone)]
pub struct JudgedTorrent {
    pub offer: TorrentOffer,
    /// The format that the title states.
    pub quality: Option<String>,
    /// Why it is not taken without the user's word.
    pub refusal: Option<String>,
}

/// Every torrent that was found: first those that hold the album, the best
/// first, and then the others with the reason.
pub fn judge(
    artist: &str,
    album: &str,
    offers: Vec<TorrentOffer>,
    targets: &[Target],
) -> Vec<JudgedTorrent> {
    let artist_key = key(&main_artist(artist));
    let album_key = key(bare(album));
    let wish = Wish {
        title: album.into(),
        artist: artist.into(),
        album: album.into(),
        seconds: None,
        existing: None,
    };
    let mut judged: Vec<(usize, JudgedTorrent)> = Vec::new();
    for offer in offers {
        let title = key(&offer.title);
        // An album can be named after its artist, and must then be named twice.
        let rest = title.replacen(&artist_key, " ", 1);
        let is_it = holds(&title, &artist_key)
            && (holds(
                &rest.split_whitespace().collect::<Vec<_>>().join(" "),
                &album_key,
            ) || artist_key == album_key);
        let quality = stated_quality(&offer.title);
        let refusal = if !is_it {
            Some("The title does not name this artist and album")
        } else if offer.seeders == Some(0) {
            Some("Nobody shares it")
        } else if offer.size < SMALLEST {
            Some("Too small to be an album")
        } else if offer.size > LARGEST {
            Some("Too large to be one album")
        } else if other_version(&wish, &offer.title, &[]).is_some() {
            Some("The title says that it is another version")
        } else if quality
            .as_ref()
            .is_some_and(|q| !is_wanted(&q.format, targets))
        {
            Some("Its format is not on your list")
        } else {
            None
        };
        // One that does not say comes after those that do.
        let place = quality
            .as_ref()
            .map_or(targets.len() + 1, |quality| quality.rank(targets));
        judged.push((
            place,
            JudgedTorrent {
                offer,
                quality: quality.map(|quality| quality.format.to_uppercase()),
                refusal: refusal.map(str::to_owned),
            },
        ));
    }
    judged.sort_by_key(|(place, one)| {
        let seeders = std::cmp::Reverse(one.offer.seeders);
        (one.refusal.is_some(), *place, seeders)
    });
    judged.into_iter().map(|(_, one)| one).collect()
}

/// The torrents that hold the album, the best first.
pub fn choose(
    artist: &str,
    album: &str,
    offers: Vec<TorrentOffer>,
    targets: &[Target],
) -> Vec<TorrentOffer> {
    judge(artist, album, offers, targets)
        .into_iter()
        .filter(|one| one.refusal.is_none())
        .map(|one| one.offer)
        .collect()
}

/// The file that is the song, if one is. Its path starts with the torrent's
/// title, which often is the only place that names the artist.
pub fn find_song(
    wish: &Wish,
    title: &str,
    indexer: &str,
    files: &[TorrentFile],
    targets: &[Target],
) -> Option<(usize, Judged)> {
    let stated = stated_quality(title);
    let title = title.replace(['/', '\\'], " ");
    let start = format!("{title}/");
    let offers = files.iter().map(|file| {
        let ending = file.path.rsplit_once('.').map_or("", |(_, ending)| ending);
        let format = match ending.to_lowercase().as_str() {
            "m4a" => "aac".to_owned(),
            other => other.to_owned(),
        };
        let depth = stated.as_ref().filter(|stated| stated.format == format);
        Offer {
            user: indexer.into(),
            path: format!("{start}{}", file.path),
            size: file.size,
            quality: Quality {
                bitrate: bitrate(&format, file.size, wish.seconds),
                bit_depth: depth.and_then(|stated| stated.bit_depth),
                sample_rate: None,
                format,
            },
            seconds: None,
            is_locked: false,
            has_free_slot: true,
            queue: 0,
            speed: 0,
        }
    });
    let best = rank(wish, offers.collect(), targets).into_iter().next()?;
    let path = best.offer.path.strip_prefix(&start)?;
    let place = files.iter().find(|file| file.path == path)?.place;
    best.refusal.is_none().then_some((place, best))
}

/// The bitrate of a lossy file, from its size.
fn bitrate(format: &str, size: u64, seconds: Option<u32>) -> Option<u32> {
    let seconds = seconds.filter(|&seconds| seconds > 0)?;
    if !matches!(format, "mp3" | "aac" | "ogg" | "opus") {
        return None;
    }
    let found = u32::try_from(size * 8 / 1000 / u64::from(seconds)).ok()?;
    let usual = { BITRATES.iter() }.find(|&&usual| found * 100 >= usual * 97);
    Some(usual.copied().unwrap_or(found))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::quality::default_targets;

    fn offer(title: &str, seeders: u32) -> TorrentOffer {
        TorrentOffer {
            id: title.into(),
            title: title.into(),
            indexer: "x".into(),
            size: 300_000_000,
            seeders: Some(seeders),
            hash: None,
            link: String::new(),
        }
    }

    fn titles(artist: &str, album: &str, offers: &[(&str, u32)]) -> Vec<String> {
        let offers = offers.iter().map(|(title, seeders)| offer(title, *seeders));
        let chosen = choose(artist, album, offers.collect(), &default_targets());
        chosen.into_iter().map(|offer| offer.title).collect()
    }

    #[test]
    fn the_best_quality_comes_first_and_then_the_most_seeders() {
        let found = titles(
            "Air",
            "Moon Safari (Deluxe Edition)",
            &[
                ("Air - Moon Safari (1998) [MP3 320]", 90),
                ("Air - Moon Safari (1998)", 99),
                ("Air - Moon Safari [FLAC]", 3),
                ("Air.Moon.Safari.1998.FLAC-GRP", 8),
                ("Air - Moon Safari [AAC 256]", 50),
                ("Air - Moon Safari [FLAC] dead", 0),
                ("Air - Moon Safari Live [FLAC]", 50),
                ("Air - Talkie Walkie [FLAC]", 50),
                ("Airbourne - Moon Safari [FLAC]", 50),
            ],
        );
        assert_eq!(
            found,
            [
                "Air.Moon.Safari.1998.FLAC-GRP",
                "Air - Moon Safari [FLAC]",
                "Air - Moon Safari (1998) [MP3 320]",
                "Air - Moon Safari (1998)",
            ]
        );
    }

    #[test]
    fn searches_leave_out_the_edition() {
        assert_eq!(
            query(
                "Air feat. Beck",
                "Moon Safari (Deluxe Edition) [Remastered]"
            ),
            "Air Moon Safari"
        );
        assert_eq!(query("Sigur Rós", "( )"), "Sigur Rós ");
    }

    #[test]
    fn the_song_is_found_among_the_files() {
        let file = |place, path: &str, size| TorrentFile {
            place,
            path: path.into(),
            size,
            done: 0,
            is_wanted: true,
        };
        let files = [
            file(0, "Moon Safari/01 - La femme d'argent.mp3", 17_000_000),
            file(1, "Moon Safari/02 - Sexy Boy.mp3", 12_100_000),
            file(2, "Moon Safari/02 - Sexy Boy.lrc", 1000),
            file(3, "Moon Safari/cover.jpg", 100_000),
        ];
        let wish = |title: &str| Wish {
            title: title.into(),
            artist: "Air".into(),
            album: "Moon Safari".into(),
            seconds: Some(298),
            existing: None,
        };
        let find = |title: &str| {
            let title = wish(title);
            find_song(&title, "Air - Moon Safari", "x", &files, &default_targets())
        };
        let (place, found) = find("Sexy Boy").unwrap();
        assert_eq!((place, found.offer.quality.bitrate), (1, Some(320)));
        assert!(find("Kelly Watch the Stars").is_none());
    }
}
