//! Text handling that gives the same answers as Python's.
//!
//! SoulSync's thresholds were tuned on Python's results, so "close" is not
//! enough: a ratio that is slightly off moves a song across a limit.

use std::sync::LazyLock;

use difflib::sequencematcher::SequenceMatcher;
use regex::Regex;

/// `difflib.SequenceMatcher(None, a, b).ratio()`.
///
/// The order of the arguments matters, as it does in Python. The result is
/// exactly Python's while `b` has fewer than 200 characters. Beyond that,
/// Python and the library each ignore common characters in their own way.
pub fn ratio(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    // The library's own ratio is an f32, which is too coarse to equal Python's.
    let matching: usize = SequenceMatcher::new(&a, &b)
        .get_matching_blocks()
        .iter()
        .map(|block| block.size)
        .sum();
    2.0 * matching as f64 / (a.len() + b.len()) as f64
}

/// Python's `\w` for text.
///
/// Rust's own `\w` also takes combining marks, and leaves out characters such
/// as `²` and `½`.
const WORD: &str = r"\p{L}\p{N}_";

/// Python's `\s` for text. Rust's own `\s` leaves out the four separators.
const SPACE: &str = r"\s\x1c-\x1f";

/// Whether Python's `\w` matches the character.
pub fn is_word(c: char) -> bool {
    static WORD_CHAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\w$"));
    WORD_CHAR.is_match(c.encode_utf8(&mut [0; 4]))
}

/// Whether Python's `\s` matches the character.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// A pattern copied from Python, where `\w` and `\s` keep Python's meaning.
/// Only `\b` stays Rust's: it differs next to combining marks.
#[expect(clippy::unwrap_used, reason = "the patterns are constants")]
pub fn pattern(python: &str) -> Regex {
    let text = python
        .replace(r"\w", &format!("[{WORD}]"))
        .replace(r"\s", &format!("[{SPACE}]"));
    Regex::new(&text).unwrap()
}

/// `str.strip()`.
pub fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// `str.casefold()`.
pub fn casefold(text: &str) -> String {
    caseless::default_case_fold_str(text)
}
