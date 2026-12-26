//! What the user chose on the settings page. Kept in the database, unlike the
//! addresses and keys in the settings file.

use rusqlite::{Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

use crate::rules::naming;
use crate::rules::quality::{
    Quality, Target, default_targets, is_lossless, is_upgrade, may_replace,
};

const KEY: &str = "preferences";
const MOST_TARGETS: usize = 30;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verification {
    Permissive,
    #[default]
    Balanced,
    Strict,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// The wanted qualities, the best first.
    pub targets: Vec<Target>,
    /// The place in `targets` that is good enough. A file that meets it or a
    /// better one is never replaced.
    pub good_enough: usize,
    /// Look for better files of songs that are not good enough.
    pub upgrade: bool,
    pub verification: Verification,
    pub max_mb: u32,
    pub lossless_mb_min: u32,
    pub lossy_mb_min: u32,
    /// How files are named, without the ending.
    pub template: String,
    /// Look for the lyrics of each song that is imported.
    pub lyrics: bool,
    /// Link files of a torrent into the library where that is possible, and
    /// copy only those that need other tags.
    pub links: bool,
    /// A torrent goes once it has sent this many times what it received.
    /// Without it, the ratio removes none.
    pub seed_ratio: Option<f64>,
    /// A torrent goes this many hours after its last wanted song arrived.
    /// Without it, time removes none.
    pub seed_hours: Option<u32>,
    /// Download every file of a torrent, not only the wanted songs.
    pub whole_albums: bool,
    /// Of releases that fit imported files, those on this medium come first,
    /// such as "CD" or "Vinyl". Only Discogs says.
    pub preferred_media: String,
    /// The same for the country of the pressing, such as "Japan".
    pub preferred_country: String,
    /// Write how loud each new song is, as ReplayGain.
    pub replaygain: bool,
    /// Give a new song its artist's genres, if it has none.
    pub genres: bool,
    /// The library tasks that run on their own after each scan.
    pub automatic: Automatic,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Automatic {
    pub rename: bool,
    pub retag: bool,
    pub duplicates: bool,
    pub merge: bool,
    /// Fetch the ones that are missing.
    pub lyrics: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        let targets = default_targets();
        // Any lossless file: what is above it cannot be heard, and is large.
        let good_enough = targets.iter().position(|target| {
            target.format.as_deref() == Some("flac") && target.bit_depth == Some(16)
        });
        Self {
            good_enough: good_enough.unwrap_or(0),
            targets,
            upgrade: false,
            verification: Verification::Balanced,
            max_mb: 100,
            lossless_mb_min: 15,
            lossy_mb_min: 3,
            template: naming::DEFAULT.into(),
            lyrics: true,
            links: true,
            seed_ratio: Some(1.0),
            seed_hours: Some(72),
            whole_albums: false,
            preferred_media: String::new(),
            preferred_country: String::new(),
            replaygain: false,
            genres: false,
            automatic: Automatic::default(),
        }
    }
}

impl Preferences {
    pub fn too_large(&self, size: u64, format: &str, seconds: Option<u32>) -> bool {
        let rate = if is_lossless(format) {
            self.lossless_mb_min
        } else {
            self.lossy_mb_min
        };
        let cap = u64::from(self.max_mb) * 1_000_000;
        size > cap
            || seconds.is_some_and(|s| {
                s > 0
                    && size.saturating_mul(60)
                        > u64::from(rate)
                            .saturating_mul(1_000_000)
                            .saturating_mul(s.into())
            })
    }

    pub fn load(c: &Connection) -> rusqlite::Result<Self> {
        let text: Option<String> = c
            .prepare_cached("SELECT value FROM setting WHERE key = ?1")?
            .query_row([KEY], |row| row.get(0))
            .optional()?;
        let saved = text.and_then(|text| serde_json::from_str::<Self>(&text).ok());
        Ok(saved.filter(|p| p.problem().is_none()).unwrap_or_default())
    }

    pub fn save(&self, tx: &Transaction<'_>) -> rusqlite::Result<()> {
        tx.execute(
            "INSERT INTO setting (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [KEY, &serde_json::json!(self).to_string()],
        )?;
        Ok(())
    }

    /// Why these cannot be used.
    pub fn problem(&self) -> Option<String> {
        if [self.max_mb, self.lossless_mb_min, self.lossy_mb_min].contains(&0) {
            return Some("Size limits must be positive.".into());
        }
        if self.targets.is_empty() {
            return Some("At least one quality is needed.".into());
        }
        if self.targets.len() > MOST_TARGETS || self.good_enough >= self.targets.len() {
            return Some("The list of qualities is not valid.".into());
        }
        if self
            .seed_ratio
            .is_some_and(|ratio| !ratio.is_finite() || ratio < 0.0)
        {
            return Some("The ratio cannot be below zero.".into());
        }
        naming::problem(&self.template)
    }

    /// How many of the wishes a pressing meets.
    pub fn wishes_met(&self, edition: Option<&str>) -> usize {
        let edition = edition.unwrap_or_default().to_lowercase();
        let parts: Vec<&str> = edition.split(" · ").collect();
        let has = |wish: &str| {
            let wish = wish.trim().to_lowercase();
            !wish.is_empty()
                && (parts.iter().take(2)).any(|part| part.split(", ").any(|word| word == wish))
        };
        usize::from(has(&self.preferred_media)) + usize::from(has(&self.preferred_country))
    }

    /// Whether the file should be left as it is.
    pub fn is_good_enough(&self, quality: &Quality) -> bool {
        // ALAC, WAV and the like sound the same as a FLAC of their resolution.
        let as_flac = Quality {
            format: "flac".into(),
            ..quality.clone()
        };
        quality.rank(&self.targets) <= self.good_enough
            || (is_lossless(&quality.format) && as_flac.rank(&self.targets) <= self.good_enough)
    }

    /// Sorts files by quality, the best first.
    pub fn order(&self, quality: &Quality) -> (usize, i64) {
        let rank = if is_lossless(&quality.format) {
            let format = "flac".into();
            Quality {
                format,
                ..quality.clone()
            }
            .rank(&self.targets)
        } else {
            quality.rank(&self.targets)
        };
        (rank, -(quality.score() * 1000.0) as i64)
    }

    /// Whether a measured file may take the place of another.
    pub fn is_better(&self, existing: &Quality, new: &Quality) -> bool {
        may_replace(existing, new, &self.targets) && is_upgrade(existing, new, &self.targets)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wished_medium_and_country_are_counted() {
        let preferences = Preferences {
            preferred_media: "cd".into(),
            preferred_country: "Japan".into(),
            ..Preferences::default()
        };
        assert_eq!(
            preferences.wishes_met(Some("CD, Album · Japan · Toshiba X")),
            2
        );
        assert_eq!(preferences.wishes_met(Some("Vinyl, LP · France")), 0);
        assert_eq!(preferences.wishes_met(None), 0);
    }

    #[test]
    fn track_limits_use_decimal_megabytes() {
        let p = Preferences::default();
        assert!(!p.too_large(60_000_000, "flac", Some(240)));
        assert!(p.too_large(60_000_001, "flac", Some(240)));
        assert!(p.too_large(12_000_001, "mp3", Some(240)));
        assert!(p.too_large(100_000_001, "flac", None));
    }
    #[test]
    fn lossless_is_good_enough_by_default() {
        let preferences = Preferences::default();
        assert_eq!(preferences.problem(), None);
        let quality = |format: &str, bitrate, bit_depth| Quality {
            format: format.into(),
            bitrate,
            sample_rate: Some(44_100),
            bit_depth,
        };
        assert!(preferences.is_good_enough(&quality("flac", Some(900), Some(16))));
        assert!(preferences.is_good_enough(&quality("flac", Some(1600), Some(24))));
        assert!(preferences.is_good_enough(&quality("alac", Some(900), Some(16))));
        let (mp3, aac) = (
            quality("mp3", Some(320), None),
            quality("aac", Some(256), None),
        );
        assert!(!preferences.is_good_enough(&mp3));
        assert!(!preferences.is_better(&aac, &mp3));
        assert!(!preferences.is_better(&quality("alac", None, Some(16)), &mp3));
        assert!(preferences.is_better(&aac, &quality("flac", Some(900), Some(16))));
    }
}
