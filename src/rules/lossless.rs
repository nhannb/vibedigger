//! Lossless files that were made from a lossy one, from SoulSync's
//! `core/imports/lossless_check.py`.
//!
//! A lossy encoder cuts everything above some height. Real music fades out
//! there instead. The limits only catch the certain cases, because throwing
//! away a real file is worse than letting a good-sounding fake pass.

/// The band that must hold music, and the height above which a fake is empty.
pub const MID_BAND: (u32, u32) = (13_000, 15_500);
pub const TOP_FROM: u32 = 19_500;
/// The parts to measure start at these shares of the song.
pub const PARTS: [f64; 3] = [0.2, 0.5, 0.8];
pub const PART_SECONDS: f64 = 30.0;

const MID_FLOOR: f64 = -72.0;
const TOP_CEILING: f64 = -85.0;
const CLIFF: f64 = 32.0;

/// The levels of one part in dB. `None` where nothing could be measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    pub mid: Option<f64>,
    pub top: Option<f64>,
}

impl Levels {
    /// The levels, if this part shows the cut.
    fn cut(self) -> Option<Option<(f64, f64)>> {
        let (mid, top) = self.mid.zip(self.top)?;
        let is_cut = mid >= MID_FLOOR && top <= TOP_CEILING && mid - top >= CLIFF;
        Some(is_cut.then_some((mid, top)))
    }
}

/// Why the file is a fake: only if every part that could be measured shows
/// the cut. When in doubt it is real.
pub fn fake_reason(parts: &[Levels]) -> Option<String> {
    let cuts: Vec<Option<(f64, f64)>> = parts.iter().filter_map(|part| part.cut()).collect();
    let needed = if parts.len() > 1 { 2 } else { 1 };
    if cuts.len() < needed {
        return None;
    }
    let cuts: Vec<(f64, f64)> = cuts.into_iter().collect::<Option<_>>()?;
    let (mid, top) = cuts[0];
    let (mid_to, top_from) = (f64::from(MID_BAND.1) / 1000.0, f64::from(TOP_FROM) / 1000.0);
    let checked = match cuts.len() {
        1 => String::new(),
        n => format!(" (in all {n} parts checked)"),
    };
    Some(format!(
        "lossless file made from a lossy source: music up to {mid_to} kHz ({mid:.0} dB) and \
         nothing above {top_from} kHz ({top:.0} dB), the cut an MP3 or AAC encoder makes{checked}"
    ))
}
