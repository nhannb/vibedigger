//! Which file sounds better, from SoulSync's `core/quality/model.py` and
//! `core/imports/quality_replace.py`.

use serde::{Deserialize, Serialize};

/// What is known of a file's sound. A detail that nobody stated is `None`,
/// and never counts as good.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quality {
    /// Such as "flac" or "mp3", in lower case.
    pub format: String,
    /// In kbit/s.
    pub bitrate: Option<u32>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u32>,
}

/// One line of the list of wanted qualities, the best first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    pub label: String,
    pub format: Option<String>,
    pub bit_depth: Option<u32>,
    pub min_sample_rate: Option<u32>,
    pub max_sample_rate: Option<u32>,
    pub min_bitrate: Option<u32>,
}

const LOSSY: [&str; 5] = ["mp3", "aac", "opus", "ogg", "wma"];
/// Formats that keep every detail of the recording.
const LOSSLESS: [&str; 7] = ["flac", "alac", "wav", "aiff", "ape", "wv", "dsf"];

pub fn is_lossless(format: &str) -> bool {
    LOSSLESS.contains(&format)
}

/// The usual order: 24-bit FLAC from the highest rate down, 16-bit FLAC, MP3.
pub fn default_targets() -> Vec<Target> {
    let flac = |label: &str, bit_depth, min_sample_rate| Target {
        label: label.to_owned(),
        format: Some("flac".to_owned()),
        bit_depth: Some(bit_depth),
        min_sample_rate,
        ..Target::default()
    };
    let mp3 = |label: &str, min_bitrate| Target {
        label: label.to_owned(),
        format: Some("mp3".to_owned()),
        min_bitrate: Some(min_bitrate),
        ..Target::default()
    };
    vec![
        flac("FLAC 24-bit, 192 kHz", 24, Some(192_000)),
        flac("FLAC 24-bit, 96 kHz", 24, Some(96_000)),
        flac("FLAC 24-bit, 48 kHz", 24, Some(48_000)),
        flac("FLAC 24-bit, 44.1 kHz", 24, Some(44_100)),
        flac("FLAC 16-bit", 16, None),
        mp3("MP3 320", 320),
        mp3("MP3 256", 256),
        mp3("MP3 192", 192),
    ]
}

impl Quality {
    /// Orders files within one target. Between formats it only decides where
    /// no target matched.
    pub fn score(&self) -> f64 {
        let base = match self.format.as_str() {
            "dsf" => 102.0,
            "flac" => 100.0,
            "alac" => 98.0,
            "wav" => 95.0,
            "ogg" => 70.0,
            "opus" => 65.0,
            "aac" => 60.0,
            "mp3" => 50.0,
            "wma" => 30.0,
            _ => 10.0,
        };
        if matches!(self.format.as_str(), "flac" | "alac" | "wav") {
            let rate = f64::from(stated(self.sample_rate).unwrap_or(44_100));
            let depth = f64::from(stated(self.bit_depth).unwrap_or(16));
            let rate = (rate / 192_000.0).min(1.0) * 20.0;
            base + rate + (depth - 16.0).max(0.0) / 8.0 * 10.0
        } else {
            base + (f64::from(self.bitrate.unwrap_or(0)) / 320.0).min(1.0) * 10.0
        }
    }

    pub fn meets(&self, target: &Target) -> bool {
        if let Some(format) = stated_text(target.format.as_deref())
            && format.to_lowercase() != self.format
        {
            return false;
        }
        let bitrate = self.bitrate.unwrap_or(0);
        if !self.is_within_max_rate(target)
            || stated(target.min_bitrate).is_some_and(|min| bitrate < min)
        {
            return false;
        }
        // Without the detail, only a FLAC's bitrate can hint at it.
        let hint = (self.format == "flac" && bitrate > 0).then_some(bitrate);
        if let Some(min) = stated(target.min_sample_rate) {
            let meets = match (self.sample_rate, hint) {
                (Some(rate), _) => rate >= min,
                (None, Some(bitrate)) => {
                    let depth = stated(target.bit_depth).unwrap_or(24);
                    bitrate >= least_bitrate(min, depth)
                }
                (None, None) => false,
            };
            if !meets {
                return false;
            }
        }
        match (stated(target.bit_depth), self.bit_depth) {
            (Some(min), Some(depth)) => depth >= min,
            // Any FLAC has at least 16 bits. More needs proof.
            (Some(24..), None) if self.format == "flac" => hint.is_some_and(|rate| rate >= 1450),
            _ => true,
        }
    }

    fn is_within_max_rate(&self, target: &Target) -> bool {
        let Some(max) = stated(target.max_sample_rate) else {
            return true;
        };
        if let Some(rate) = self.sample_rate {
            return rate <= max;
        }
        match stated(self.bitrate) {
            Some(bitrate) if self.format == "flac" => {
                let least = target.bit_depth.unwrap_or(0).max(24);
                let depth = stated(self.bit_depth).unwrap_or(least);
                u64::from(bitrate) * 1000 <= u64::from(max) * 2 * u64::from(depth)
            }
            _ => true,
        }
    }

    /// The first target that it meets, or the length of the list.
    pub fn rank(&self, targets: &[Target]) -> usize {
        let place = targets.iter().position(|target| self.meets(target));
        place.unwrap_or(targets.len())
    }

    /// For people, such as "FLAC 24-bit, 96 kHz" or "MP3 320".
    pub fn label(&self) -> String {
        let format = self.format.to_uppercase();
        let depth = stated(self.bit_depth).map(|depth| format!("{depth}-bit"));
        let rate = stated(self.sample_rate)
            .map(|rate| format!("{} kHz", f64::from(rate) / 1000.0))
            .filter(|_| is_lossless(&self.format));
        let details: Vec<String> = depth.into_iter().chain(rate).collect();
        match stated(self.bitrate) {
            _ if !details.is_empty() => format!("{format} {}", details.join(", ")),
            Some(bitrate) if !is_lossless(&self.format) => format!("{format} {bitrate}"),
            _ => format,
        }
    }
}

/// SoulSync reads 0 as "not stated".
fn stated(value: Option<u32>) -> Option<u32> {
    value.filter(|&value| value > 0)
}

fn stated_text(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

/// The least that a compressed stereo file of this resolution takes.
fn least_bitrate(sample_rate: u32, bit_depth: u32) -> u32 {
    let raw = f64::from(sample_rate) * 2.0 * f64::from(bit_depth) / 1000.0;
    // Rounds down, as in SoulSync.
    (raw * 0.55) as u32
}

/// The places of the candidates to use, the best first: those that meet the
/// best target that any of them meets. When none meets one, all of them if
/// `fallback`, with the wanted formats first.
pub fn best_first(candidates: &[Quality], targets: &[Target], fallback: bool) -> Vec<usize> {
    let mut places: Vec<usize> = (0..candidates.len()).collect();
    let score = |i: usize| candidates[i].score();
    let ranks: Vec<usize> = candidates.iter().map(|one| one.rank(targets)).collect();
    let best = ranks.iter().copied().min().unwrap_or(0);
    if targets.is_empty() {
        places.sort_by(|&a, &b| score(b).total_cmp(&score(a)));
    } else if best < targets.len() {
        places.retain(|&i| ranks[i] == best);
        places.sort_by(|&a, &b| score(b).total_cmp(&score(a)));
    } else if fallback {
        let is_wanted = |i: usize| {
            let formats = targets.iter().filter_map(|t| t.format.as_deref());
            { formats }.any(|format| format.eq_ignore_ascii_case(&candidates[i].format))
        };
        places.sort_by(|&a, &b| {
            let wanted = is_wanted(b).cmp(&is_wanted(a));
            wanted.then(score(b).total_cmp(&score(a)))
        });
    } else {
        places.clear();
    }
    places
}

/// Whether a file may replace another. Both were measured. What could not be
/// measured is no reason to replace anything.
pub fn is_upgrade(existing: &Quality, incoming: &Quality, targets: &[Target]) -> bool {
    let is_lossy = |quality: &Quality| LOSSY.contains(&quality.format.as_str());
    let is_unclear = |quality: &Quality| is_lossy(quality) && stated(quality.bitrate).is_none();
    if targets.is_empty() || is_unclear(existing) || is_unclear(incoming) {
        return false;
    }
    let (old, new) = (existing.rank(targets), incoming.rank(targets));
    if new == targets.len() {
        return false;
    }
    if new != old {
        return new < old;
    }
    let is_measured = |quality: &Quality| {
        stated(quality.sample_rate)
            .and(stated(quality.bit_depth))
            .is_some()
    };
    existing.format == incoming.format
        && (is_lossy(existing) || (is_measured(existing) && is_measured(incoming)))
        && incoming.score() > existing.score()
}

/// Whether a candidate that was not measured yet is known to be no better.
/// From `candidate_refusal` in SoulSync's `core/library2/upgrade_attempts.py`.
pub fn is_known_no_better(existing: &Quality, offered: &Quality, targets: &[Target]) -> bool {
    if !is_lossless(&offered.format) && stated(offered.bitrate).is_none() {
        return false;
    }
    let (old, new) = (existing.rank(targets), offered.rank(targets));
    new > old || (new == old && offered.score() <= existing.score())
}

/// Whether trading one format for the other can be an improvement at all.
///
/// SoulSync ranks a format that is not on the list below everything on it. An
/// ALAC file would then make way for an MP3, and an AAC one for an MP3 that
/// may well sound worse.
pub fn may_replace(existing: &Quality, offered: &Quality, targets: &[Target]) -> bool {
    is_lossless(&offered.format)
        || (!is_lossless(&existing.format) && existing.rank(targets) < targets.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_say_what_is_known() {
        let quality = |format: &str, bitrate, sample_rate, bit_depth| Quality {
            format: format.to_owned(),
            bitrate,
            sample_rate,
            bit_depth,
        };
        for (quality, label) in [
            (
                quality("flac", Some(900), Some(44_100), Some(16)),
                "FLAC 16-bit, 44.1 kHz",
            ),
            (quality("flac", Some(900), None, None), "FLAC"),
            (quality("mp3", Some(320), Some(44_100), None), "MP3 320"),
            (quality("mp3", None, None, None), "MP3"),
        ] {
            assert_eq!(quality.label(), label);
        }
    }
}
