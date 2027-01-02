//! What a file's tags and name should say, from the database.

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::probe::Probe;
use lofty::tag::{Accessor, ItemKey, ItemValue, Tag, TagExt, TagItem};
use rusqlite::{Connection, OptionalExtension};

use super::folder::Values;
use super::measure::Gain;
use super::tags::SongTags;
use crate::rules::naming::{self, Names};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sheet {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub album_artist_mbid: Option<String>,
    pub kind: String,
    pub date: Option<String>,
    pub disc: u32,
    pub discs: u32,
    pub number: Option<u32>,
    /// Songs on the same disc.
    pub songs: u32,
    pub isrc: Option<String>,
    pub recording_mbid: Option<String>,
    pub cover_url: Option<String>,
    /// Set for a file that goes into a stored folder: the release ID that the
    /// files there have, or that they have none. Its year is theirs too.
    pub release: Option<Option<String>>,
}

impl Sheet {
    pub fn of_track(c: &Connection, track: i64) -> rusqlite::Result<Option<Self>> {
        c.prepare_cached(
            "SELECT track.title, artist_credit, album.title, artist.name, artist.mbid, kind,
                    release_date, disc,
                    (SELECT max(disc) FROM track AS t WHERE t.album_id = album.id),
                    number,
                    (SELECT count(*) FROM track AS t
                     WHERE t.album_id = album.id AND t.disc = track.disc),
                    isrc, recording_mbid, cover_url
             FROM track JOIN album ON album.id = album_id JOIN artist ON artist.id = artist_id
             WHERE track.id = ?1",
        )?
        .query_row([track], |row| {
            Ok(Self {
                title: row.get(0)?,
                artist: row.get(1)?,
                album: row.get(2)?,
                album_artist: row.get(3)?,
                album_artist_mbid: row.get(4)?,
                kind: row.get(5)?,
                date: row.get(6)?,
                disc: row.get(7)?,
                discs: row.get(8)?,
                number: row.get(9)?,
                songs: row.get(10)?,
                isrc: row.get(11)?,
                recording_mbid: row.get(12)?,
                cover_url: row.get(13)?,
                release: None,
            })
        })
        .optional()
    }

    /// The sheet of a file in a folder whose files say this about their album.
    pub fn in_folder(&self, values: &Values) -> Self {
        let mut sheet = self.clone();
        if sheet.album_artist.trim().to_lowercase() != values.album_artist.trim().to_lowercase() {
            sheet.album_artist_mbid = None;
        }
        sheet.album.clone_from(&values.album);
        sheet.album_artist.clone_from(&values.album_artist);
        // A full date stays where its year is the folder's.
        let year = sheet.date.as_deref().and_then(|date| date.get(..4));
        if year != values.year.as_deref() {
            sheet.date.clone_from(&values.year);
        }
        sheet.release = Some(values.release.clone());
        sheet
    }

    /// The path in the music folder, without an ending.
    pub fn path(&self, template: &str) -> String {
        naming::path(
            template,
            &Names {
                artist: &self.album_artist,
                album: &self.album,
                year: self.date.as_deref().and_then(|date| date.get(..4)),
                disc: self.disc,
                number: self.number,
                title: &self.title,
            },
        )
    }

    fn is_named_by(&self, tag: &Tag) -> bool {
        // A track number and album title alone can match an unrelated
        // self-titled release or a compilation. Respect absent optional tags.
        let agrees = |value: &str, expected: &str| {
            value.trim().is_empty()
                || expected.is_empty()
                || value.trim().to_lowercase() == expected.trim().to_lowercase()
        };
        let album = tag.album();
        album.is_some_and(|album| album.trim().to_lowercase() == self.album.to_lowercase())
            && tag.title().is_none_or(|title| agrees(&title, &self.title))
            && tag
                .get_string(ItemKey::AlbumArtist)
                .is_none_or(|artist| agrees(artist, &self.album_artist))
            && self.number.is_some()
            && tag.track() == self.number
            && tag.disk().unwrap_or(1) == self.disc
    }

    /// Each tag that differs, as its name, what the file says, and what it
    /// should say. Tags that the database does not know are left alone.
    pub fn differences(&self, tags: &SongTags) -> Vec<(&'static str, String, String)> {
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        let number = |value: Option<u32>| value.map(|n| n.to_string()).unwrap_or_default();
        let mut pairs = vec![
            ("Title", text(&tags.title), self.title.clone()),
            ("Artist", text(&tags.artist), self.artist.clone()),
            ("Album", text(&tags.album), self.album.clone()),
            (
                "Album artist",
                text(&tags.album_artist),
                self.album_artist.clone(),
            ),
            ("Song number", number(tags.number), number(self.number)),
            // Many files leave out the disc of an album with only one.
            (
                "Disc",
                number(Some(tags.disc.unwrap_or(1))),
                self.disc.to_string(),
            ),
        ];
        let year = |date: &Option<String>| text(date).chars().take(4).collect::<String>();
        pairs.push(("Year", year(&tags.date), year(&self.date)));
        pairs.retain(|(_, is, should)| !should.is_empty() && is != should);
        pairs
    }

    /// Whether the file can stay as it is: its visible tags are right, it has a
    /// cover if there is one, and no ids of another release.
    pub fn is_in(&self, path: &Path, has_cover: bool) -> bool {
        let Ok((_, tags)) = super::tags::read(path) else {
            return false;
        };
        let file = catch_unwind(|| lofty::read_from_path(path));
        let Ok(Ok(file)) = file else {
            return false;
        };
        let Some(tag) = file.primary_tag() else {
            return false;
        };
        let is_foreign = OTHER_RELEASE.iter().any(|key| {
            let is_folders = *key == ItemKey::MusicBrainzReleaseId && self.release.is_some();
            !is_folders && tag.get_string(*key).is_some()
        });
        let is_like_folder = self.release.as_ref().is_none_or(|release| {
            let year = |date: Option<&str>| date.and_then(|date| date.get(..4).map(str::to_owned));
            tags.release_mbid == *release
                && year(tags.date.as_deref()) == year(self.date.as_deref())
        });
        self.differences(&tags).is_empty()
            && !is_foreign
            && is_like_folder
            && (tag.picture_count() > 0 || !has_cover)
    }
}

/// Ids of whoever shared a file point to another release.
const OTHER_RELEASE: [ItemKey; 3] = [
    ItemKey::MusicBrainzReleaseId,
    ItemKey::MusicBrainzReleaseGroupId,
    ItemKey::MusicBrainzTrackId,
];

/// A picture as it came from a provider.
#[derive(Debug, Clone)]
pub struct Cover(pub Vec<u8>);

/// Writes the tags, and the cover if the file has none.
///
/// A copy is changed and then takes the file's place, so a crash leaves
/// either the old file or the new one.
pub fn write_tags(path: &Path, sheet: &Sheet, cover: Option<&Cover>) -> Result<(), String> {
    change_copy(path, |tag| fill_in(tag, sheet, cover, false))
}

/// The same for a file of the user's own. Its release ids stay when its tags
/// name this album and this song already, as after another tagger.
pub fn write_own_tags(path: &Path, sheet: &Sheet, cover: Option<&Cover>) -> Result<(), String> {
    change_copy(path, |tag| {
        let is_same = sheet.is_named_by(tag);
        fill_in(tag, sheet, cover, is_same);
    })
}

/// Tags beyond what names a song, each only if the user asked for it.
#[derive(Debug, Clone, Default)]
pub struct Extras {
    /// The artist's genres, the most used first.
    pub genres: Vec<String>,
    pub gain: Option<Gain>,
}

impl Extras {
    pub fn is_empty(&self) -> bool {
        self.genres.is_empty() && self.gain.is_none()
    }
}

/// Writes the extras. A genre that the file has stays.
pub fn write_extras(path: &Path, extras: &Extras) -> Result<(), String> {
    change_copy(path, |tag| {
        if tag.genre().is_none() {
            for genre in &extras.genres {
                tag.push(TagItem::new(ItemKey::Genre, ItemValue::Text(genre.clone())));
            }
        }
        if let Some(Gain { gain, peak }) = extras.gain {
            tag.insert_text(ItemKey::ReplayGainTrackGain, format!("{gain:.2} dB"));
            tag.insert_text(ItemKey::ReplayGainTrackPeak, format!("{peak:.6}"));
        }
    })
}

/// Writes only these tags, each as its name, the old value and the new one.
pub fn correct_tags(path: &Path, changes: &[(String, String, String)]) -> Result<(), String> {
    change_copy(path, |tag| {
        for (name, _, value) in changes {
            let number = value.parse().ok();
            match (name.as_str(), number) {
                ("Title", _) => tag.set_title(value.clone()),
                ("Artist", _) => tag.set_artist(value.clone()),
                ("Album", _) => tag.set_album(value.clone()),
                ("Album artist", _) => {
                    tag.insert_text(ItemKey::AlbumArtist, value.clone());
                }
                ("Year", _) => {
                    tag.insert_text(ItemKey::RecordingDate, value.clone());
                }
                ("Song number", Some(number)) => tag.set_track(number),
                ("Disc", Some(number)) => tag.set_disk(number),
                _ => {}
            }
        }
    })
}

fn change_copy(path: &Path, edit: impl Fn(&mut Tag)) -> Result<(), String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let copy = path.with_file_name(format!(".vibedigger-tags-{}.{ending}", std::process::id()));
    let result = fs::copy(path, &copy)
        .map_err(|error| error.to_string())
        .and_then(|_| {
            // A damaged file must not stop the app.
            catch_unwind(AssertUnwindSafe(|| change(&copy, &edit)))
                .unwrap_or_else(|_| Err("the tag writer crashed on this file".into()))
        })
        .and_then(|()| {
            let file = fs::File::open(&copy).map_err(|error| error.to_string())?;
            file.sync_all().map_err(|error| error.to_string())?;
            fs::rename(&copy, path).map_err(|error| error.to_string())
        });
    if result.is_err() {
        let _ = fs::remove_file(&copy);
    }
    result
}

fn change(path: &Path, edit: impl Fn(&mut Tag)) -> Result<(), String> {
    let mut file = Probe::open(path)
        .map_err(|error| error.to_string())?
        .options(ParseOptions::new())
        .guess_file_type()
        .map_err(|error| error.to_string())?
        .read()
        .map_err(|error| error.to_string())?;
    let kind = file.primary_tag_type();
    if file.primary_tag().is_none() {
        // What an unusual tag holds moves along.
        let mut tag = file.first_tag().cloned().unwrap_or_else(|| Tag::new(kind));
        tag.re_map(kind);
        file.insert_tag(tag);
    }
    let Some(tag) = file.primary_tag_mut() else {
        return Err("this format cannot hold tags".into());
    };
    edit(tag);
    if tag.is_empty() {
        return Err("there is nothing to write".into());
    }
    file.save_to_path(path, WriteOptions::default())
        .map_err(|error| error.to_string())
}

fn fill_in(tag: &mut Tag, sheet: &Sheet, cover: Option<&Cover>, keeps_ids: bool) {
    // An artist id must not follow a different album artist when the
    // replacement sheet has no id to overwrite it with.
    if sheet.album_artist_mbid.is_none()
        && tag.get_string(ItemKey::AlbumArtist).is_some_and(|artist| {
            artist.trim().to_lowercase() != sheet.album_artist.trim().to_lowercase()
        })
    {
        tag.remove_key(ItemKey::MusicBrainzReleaseArtistId);
    }
    tag.set_title(sheet.title.clone());
    tag.set_artist(sheet.artist.clone());
    tag.set_album(sheet.album.clone());
    tag.set_disk(sheet.disc);
    tag.set_disk_total(sheet.discs.max(1));
    if let Some(number) = sheet.number {
        tag.set_track(number);
        tag.set_track_total(sheet.songs.max(number));
    }
    let kind = match sheet.kind.as_str() {
        "compilation" => "album; compilation",
        kind => kind,
    };
    for (key, value) in [
        (ItemKey::AlbumArtist, Some(sheet.album_artist.as_str())),
        (ItemKey::RecordingDate, sheet.date.as_deref()),
        (ItemKey::Isrc, sheet.isrc.as_deref()),
        (
            ItemKey::MusicBrainzRecordingId,
            sheet.recording_mbid.as_deref(),
        ),
        (
            ItemKey::MusicBrainzReleaseArtistId,
            sheet.album_artist_mbid.as_deref(),
        ),
        (ItemKey::MusicBrainzReleaseType, Some(kind)),
    ] {
        if let Some(value) = value {
            tag.insert_text(key, value.to_owned());
        }
    }
    if !keeps_ids {
        for key in OTHER_RELEASE {
            tag.remove_key(key);
        }
    }
    // A file in a stored folder says what its neighbours say.
    if let Some(release) = &sheet.release {
        if sheet.date.is_none() {
            for key in [ItemKey::RecordingDate, ItemKey::ReleaseDate, ItemKey::Year] {
                tag.remove_key(key);
            }
        }
        match release {
            Some(id) => {
                tag.insert_text(ItemKey::MusicBrainzReleaseId, id.clone());
            }
            None => tag.remove_key(ItemKey::MusicBrainzReleaseId),
        }
    }
    if tag.picture_count() == 0
        && let Some(cover) = cover
        && let Some(kind) = image_kind(&cover.0)
    {
        tag.push_picture(
            Picture::unchecked(cover.0.clone())
                .pic_type(PictureType::CoverFront)
                .mime_type(kind)
                .build(),
        );
    }
}

fn image_kind(bytes: &[u8]) -> Option<MimeType> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(MimeType::Jpeg)
    } else if bytes.starts_with(b"\x89PNG") {
        Some(MimeType::Png)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use lofty::tag::TagType;

    use super::*;

    #[test]
    fn matching_album_and_position_do_not_override_conflicting_credits() {
        let sheet = Sheet {
            title: "Signal".into(),
            album: "Greatest Hits".into(),
            album_artist: "Air".into(),
            disc: 1,
            number: Some(1),
            ..Sheet::default()
        };
        let mut tag = Tag::new(TagType::VorbisComments);
        tag.set_album(sheet.album.clone());
        tag.set_track(1);
        tag.set_title("Other".into());
        assert!(!sheet.is_named_by(&tag));
        tag.set_title(sheet.title.clone());
        tag.insert_text(ItemKey::AlbumArtist, "AIR".into());
        assert!(sheet.is_named_by(&tag));
        tag.insert_text(ItemKey::AlbumArtist, "Another artist".into());
        tag.insert_text(ItemKey::MusicBrainzReleaseArtistId, "another-id".into());
        tag.insert_text(ItemKey::MusicBrainzReleaseId, "another-release".into());
        let same = sheet.is_named_by(&tag);
        assert!(!same);
        fill_in(&mut tag, &sheet, None, same);
        assert_eq!(tag.get_string(ItemKey::MusicBrainzReleaseArtistId), None);
        assert_eq!(tag.get_string(ItemKey::MusicBrainzReleaseId), None);
        assert_eq!(tag.get_string(ItemKey::AlbumArtist), Some("Air"));
    }

    #[test]
    fn release_ids_stay_only_on_a_file_that_names_this_song() {
        let sheet = Sheet {
            title: "Sexy Boy".into(),
            album: "Moon Safari".into(),
            disc: 1,
            number: Some(2),
            ..Sheet::default()
        };
        let mut tag = Tag::new(TagType::VorbisComments);
        tag.set_album("moon safari".into());
        tag.set_track(2);
        assert!(sheet.is_named_by(&tag));
        tag.insert_text(ItemKey::MusicBrainzReleaseId, "theirs".into());
        fill_in(&mut tag, &sheet, None, true);
        assert_eq!(
            tag.get_string(ItemKey::MusicBrainzReleaseId),
            Some("theirs")
        );

        tag.set_track(3);
        assert!(!sheet.is_named_by(&tag));
        fill_in(&mut tag, &sheet, None, false);
        assert_eq!(tag.get_string(ItemKey::MusicBrainzReleaseId), None);
    }
}
