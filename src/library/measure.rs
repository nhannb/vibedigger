//! Listening to a file with ffmpeg: is it whole, is it as good as it says,
//! and what does it sound like?

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

use crate::rules::lossless::{Levels, MID_BAND, PART_SECONDS, PARTS, TOP_FROM};

const LONGEST_RUN: Duration = Duration::from_secs(300);
/// More than an AcoustID fingerprint needs is not sent there anyway.
const FINGERPRINT_SECONDS: u32 = 120;
/// Shorter files have too little to measure.
const SHORTEST: f64 = 8.0;

#[derive(Debug, thiserror::Error)]
pub enum MeasureError {
    #[error("ffmpeg could not be started: {0}")]
    NoProgram(std::io::Error),
    #[error("ffmpeg took too long")]
    TooSlow,
    #[error("ffmpeg cannot read it: {0}")]
    Unreadable(String),
}

struct Output {
    out: String,
    /// The messages, without the ones about its own build.
    log: String,
}

async fn ffmpeg(args: &[&str], file: &Path, then: &[&str]) -> Result<Output, MeasureError> {
    let mut command = Command::new("ffmpeg");
    command
        .args(["-nostdin", "-hide_banner", "-nostats"])
        .args(args)
        .arg("-i")
        // Without this, a name such as "concat:x" would be read as a protocol.
        .arg(format!("file:{}", file.display()))
        .args(["-map", "0:a:0"])
        .args(then)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(LONGEST_RUN, command.output())
        .await
        .map_err(|_| MeasureError::TooSlow)?
        .map_err(MeasureError::NoProgram)?;
    let log = String::from_utf8_lossy(&output.stderr).into_owned();
    if !output.status.success() {
        let last = log.lines().last().unwrap_or("no reason given");
        return Err(MeasureError::Unreadable(last.to_owned()));
    }
    Ok(Output {
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        log,
    })
}

/// Whether ffmpeg runs, and can make fingerprints.
pub async fn check() -> Result<(), String> {
    let run = Command::new("ffmpeg")
        .args(["-hide_banner", "-muxers"])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = run.await.map_err(|error| error.to_string())?;
    if String::from_utf8_lossy(&output.stdout).contains("chromaprint") {
        Ok(())
    } else {
        Err("it was built without chromaprint, so it cannot make fingerprints".into())
    }
}

/// Decodes the whole file. Answers its real length in seconds.
pub async fn decode(file: &Path) -> Result<f64, MeasureError> {
    let args = ["-v", "error", "-progress", "pipe:1"];
    let output = ffmpeg(&args, file, &["-f", "null", "-"]).await?;
    let micros = output.out.lines().rev().find_map(|line| {
        let value = line.strip_prefix("out_time_us=")?;
        value.trim().parse::<f64>().ok()
    });
    // One broken frame is not worth losing a song over. Many are.
    let errors = output.log.lines().filter(|line| !line.trim().is_empty());
    if errors.count() > 10 {
        return Err(MeasureError::Unreadable("it is damaged".into()));
    }
    Ok(micros.unwrap_or(0.0) / 1_000_000.0)
}

/// The level that ReplayGain 2 brings every song to.
const REFERENCE_LUFS: f64 = -18.0;

/// What ReplayGain says about a song.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gain {
    /// In dB, to reach the reference level.
    pub gain: f64,
    /// The highest sample, where 1.0 is full scale.
    pub peak: f64,
}

/// Measures the whole file by EBU R 128. `None` for silence.
pub async fn replay_gain(file: &Path) -> Result<Option<Gain>, MeasureError> {
    let filter = "ebur128=peak=true:framelog=verbose";
    let output = ffmpeg(&[], file, &["-af", filter, "-f", "null", "-"]).await?;
    Ok(summary(&output.log))
}

/// Reads the summary at the end of what ebur128 writes.
fn summary(log: &str) -> Option<Gain> {
    let last = |name: &str, unit: &str| {
        log.lines().rev().find_map(|line| {
            let value = line.trim().strip_prefix(name)?.trim();
            value.strip_suffix(unit)?.trim().parse::<f64>().ok()
        })
    };
    let loudness = last("I:", "LUFS")?;
    let peak = last("Peak:", "dBFS")?;
    // It says -70 for what it cannot hear.
    (loudness > -70.0 && peak.is_finite()).then(|| Gain {
        gain: REFERENCE_LUFS - loudness,
        peak: 10f64.powf(peak / 20.0),
    })
}

/// How loud the middle and the top of the sound are in three parts of it.
///
/// Empty when the file is too short or cannot hold the top.
pub async fn levels(
    file: &Path,
    seconds: f64,
    sample_rate: u32,
) -> Result<Vec<Levels>, MeasureError> {
    if sample_rate < 44_100 || seconds < SHORTEST {
        return Ok(Vec::new());
    }
    let mut starts: Vec<f64> = PARTS
        .iter()
        .map(|share| (seconds * share).min(seconds - PART_SECONDS).max(0.0))
        .collect();
    starts.dedup();
    let mut parts = Vec::new();
    for start in starts {
        let middle = format!("highpass=f={},lowpass=f={}", MID_BAND.0, MID_BAND.1);
        let top = format!("highpass=f={TOP_FROM}");
        parts.push(Levels {
            mid: loudness(file, start, &middle, sample_rate).await?,
            top: loudness(file, start, &top, sample_rate).await?,
        });
    }
    Ok(parts)
}

async fn loudness(
    file: &Path,
    start: f64,
    filter: &str,
    sample_rate: u32,
) -> Result<Option<f64>, MeasureError> {
    // One filter is too gentle, so four in a row.
    let mut filters = [filter; 4].join(",");
    if sample_rate > 48_000 {
        filters = format!("aresample=44100,{filters}");
    }
    filters.push_str(",volumedetect");
    let (start, length) = (format!("{start:.3}"), PART_SECONDS.to_string());
    let args = ["-ss", &start, "-t", &length];
    let output = ffmpeg(&args, file, &["-af", &filters, "-f", "null", "-"]).await?;
    let found = output.log.lines().find_map(|line| {
        let (_, value) = line.split_once("mean_volume:")?;
        value.trim().strip_suffix("dB")?.trim().parse().ok()
    });
    Ok(found)
}

/// The Chromaprint fingerprint, as `fpcalc` writes it.
pub async fn fingerprint(file: &Path) -> Result<String, MeasureError> {
    let length = FINGERPRINT_SECONDS.to_string();
    let args = ["-v", "error", "-t", &length];
    let then = ["-f", "chromaprint", "-fp_format", "base64", "-"];
    let output = ffmpeg(&args, file, &then).await?;
    Ok(output.out.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gain_brings_a_song_to_the_reference() {
        let log = "  Integrated loudness:\n    I:         -12.0 LUFS\n    Threshold: -22.0 LUFS\n  True peak:\n    Peak:        0.0 dBFS\n";
        assert_eq!(
            summary(log),
            Some(Gain {
                gain: -6.0,
                peak: 1.0
            })
        );
        assert_eq!(
            summary("    I:         -70.0 LUFS\n    Peak:  -inf dBFS"),
            None
        );
    }
}
