//! Reading one audio file's tags and audio details.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use lofty::config::ParseOptions;
use lofty::file::{AudioFile, FileType, TaggedFile, TaggedFileExt};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, Tag};

use crate::rules::discography::ReleaseKind;

/// File endings the scan looks at, in lower case.
const AUDIO_ENDINGS: &[&str] = &[
    "aac", "aif", "aiff", "ape", "flac", "m4a", "mp3", "mpc", "oga", "ogg", "opus", "wav", "wv",
];

pub fn is_audio(file_name: &str) -> bool {
    file_name
        .rsplit_once('.')
        .is_some_and(|(_, ending)| AUDIO_ENDINGS.contains(&ending.to_ascii_lowercase().as_str()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct AudioInfo {
    pub format: &'static str,
    /// In kbit/s.
    pub bitrate: Option<u32>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub duration_ms: u64,
}

/// What the tags say. Empty tags are `None`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SongTags {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album_artist: Option<String>,
    pub album: Option<String>,
    pub disc: Option<u32>,
    pub number: Option<u32>,
    pub date: Option<String>,
    pub release_mbid: Option<String>,
    pub original_date: Option<String>,
    pub kind: Option<ReleaseKind>,
    pub isrc: Option<String>,
    pub recording_mbid: Option<String>,
    pub album_artist_mbid: Option<String>,
    pub catalog_number: Option<String>,
}

/// Reads a file, or says why it cannot be read.
pub fn read(path: &Path) -> Result<(AudioInfo, SongTags), String> {
    // A damaged file must cost one line in the report, not the whole scan.
    catch_unwind(AssertUnwindSafe(|| read_file(path)))
        .unwrap_or_else(|_| Err("the tag reader crashed on this file".into()))
}

fn read_file(path: &Path) -> Result<(AudioInfo, SongTags), String> {
    let options = ParseOptions::new().read_cover_art(false);
    let file = Probe::open(path)
        .map_err(|error| error.to_string())?
        .options(options)
        // By content, because a file can have the wrong ending.
        .guess_file_type()
        .map_err(|error| error.to_string())?
        .read()
        .map_err(|error| error.to_string())?;
    let tags = file.primary_tag().or_else(|| file.first_tag());
    Ok((audio_info(&file), tags.map(song_tags).unwrap_or_default()))
}

fn audio_info(file: &TaggedFile) -> AudioInfo {
    let properties = file.properties();
    let format = match file.file_type() {
        FileType::Flac => "flac",
        FileType::Mpeg => "mp3",
        // Only the lossless codec in this container states a bit depth.
        FileType::Mp4 if properties.bit_depth().is_some() => "alac",
        FileType::Mp4 | FileType::Aac => "aac",
        FileType::Vorbis => "ogg",
        FileType::Opus => "opus",
        FileType::Wav => "wav",
        FileType::Aiff => "aiff",
        FileType::WavPack => "wv",
        FileType::Ape => "ape",
        FileType::Mpc => "mpc",
        _ => "unknown",
    };
    AudioInfo {
        format,
        bitrate: properties.audio_bitrate().filter(|&rate| rate > 0),
        sample_rate: properties.sample_rate(),
        bit_depth: properties.bit_depth(),
        duration_ms: u64::try_from(properties.duration().as_millis()).unwrap_or(u64::MAX),
    }
}

fn song_tags(tag: &Tag) -> SongTags {
    let text = |key: ItemKey| {
        let value = tag.get_string(key)?.trim().trim_matches('\0');
        (!value.is_empty()).then(|| value.to_owned())
    };
    let is_compilation = text(ItemKey::FlagCompilation).is_some_and(|flag| flag == "1");
    // MusicBrainz tags hold "album; compilation", or one item for each type.
    let types: Vec<String> = tag
        .get_strings(ItemKey::MusicBrainzReleaseType)
        .flat_map(|types| types.split([';', '/']))
        .map(|kind| kind.trim().to_owned())
        .collect();
    SongTags {
        title: text(ItemKey::TrackTitle),
        artist: text(ItemKey::TrackArtist),
        album_artist: text(ItemKey::AlbumArtist),
        album: text(ItemKey::AlbumTitle),
        disc: tag.disk().filter(|&disc| disc > 0),
        number: tag.track().filter(|&number| number > 0),
        release_mbid: text(ItemKey::MusicBrainzReleaseId).filter(|v| is_mbid(v)),
        original_date: text(ItemKey::OriginalReleaseDate),
        date: text(ItemKey::RecordingDate)
            .or_else(|| text(ItemKey::ReleaseDate))
            .or_else(|| text(ItemKey::Year))
            .filter(|date| release_year(date).is_some()),
        kind: match types.split_first() {
            _ if is_compilation => Some(ReleaseKind::Compilation),
            Some((primary, secondary)) => Some(ReleaseKind::from_types(primary, secondary)),
            None => None,
        },
        isrc: text(ItemKey::Isrc),
        catalog_number: text(ItemKey::CatalogNumber),
        recording_mbid: text(ItemKey::MusicBrainzRecordingId).filter(|id| is_mbid(id)),
        // Several ids mean several artists, which is not the one artist of
        // that name.
        album_artist_mbid: text(ItemKey::MusicBrainzReleaseArtistId).filter(|id| is_mbid(id)),
    }
}

fn is_mbid(id: &str) -> bool {
    id.len() == 36
        && id.char_indices().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// The year a date starts with, if it is a sensible one.
pub fn release_year(date: &str) -> Option<i64> {
    let year = date.get(..4)?.parse().ok()?;
    (1000..=3000).contains(&year).then_some(year)
}
