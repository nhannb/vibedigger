//! When to look for a better copy again, from SoulSync's
//! `core/library2/upgrade_attempts.py`.

const DAY: f64 = 24.0 * 60.0 * 60.0;
const LONGEST_DAYS: f64 = 90.0;

/// The last attempt to better a file, as Unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Attempt {
    pub at: i64,
    /// Attempts so far that found nothing better for this file.
    pub count: u32,
    pub file: Option<i64>,
}

/// The wait after this many attempts. It doubles each time.
pub fn wait_days(count: u32, first_days: f64) -> f64 {
    let doublings = i32::try_from(count.saturating_sub(1)).unwrap_or(i32::MAX);
    (first_days * 2_f64.powi(doublings)).min(LONGEST_DAYS)
}

/// Whether the wait is over. A new file starts from the beginning.
pub fn is_due(last: Option<Attempt>, file: Option<i64>, first_days: f64, now: i64) -> bool {
    let Some(last) = last else {
        return true;
    };
    let is_new_file = file.zip(last.file).is_some_and(|(now, then)| now != then);
    let wait = wait_days(last.count.max(1), first_days) * DAY;
    is_new_file || now as f64 >= last.at as f64 + wait
}

/// The record of an attempt that is made now.
pub fn next(last: Option<Attempt>, file: Option<i64>, now: i64) -> Attempt {
    let same = last.filter(|last| file.is_some() && last.file == file);
    Attempt {
        at: now,
        count: same.map_or(1, |last| last.count.max(1) + 1),
        file,
    }
}
