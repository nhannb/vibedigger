//! Text handling that gives the same answers as Python's.
//!
//! SoulSync's thresholds were tuned on Python's results, so "close" is not
//! enough: a ratio that is slightly off moves a song across a limit.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

/// Python treats a text of this many characters or more as long, and then
/// ignores its most common characters when looking for matches.
const LONG_TEXT: usize = 200;

/// `difflib.SequenceMatcher(None, a, b).ratio()`.
///
/// The order of the arguments matters, as it does in Python.
pub fn ratio(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let total = a.len() + b.len();
    if total == 0 {
        return 1.0;
    }
    2.0 * matching_chars(&a, &b) as f64 / total as f64
}

/// Total length of the matching blocks, found the way Python finds them.
fn matching_chars(a: &[char], b: &[char]) -> usize {
    let positions = useful_positions(b);
    // `lengths[j + 1]` is the length of the common run ending at the previous
    // character of `a` and at `b[j]`. It is reused, and always all zero
    // between calls.
    let mut lengths = vec![0; b.len() + 1];
    let mut matched = 0;
    let mut pending = vec![(0, a.len(), 0, b.len())];
    while let Some((a_from, a_to, b_from, b_to)) = pending.pop() {
        let (i, j, size) =
            longest_match(a, b, &positions, &mut lengths, (a_from, a_to, b_from, b_to));
        if size == 0 {
            continue;
        }
        matched += size;
        if a_from < i && b_from < j {
            pending.push((a_from, i, b_from, j));
        }
        if i + size < a_to && j + size < b_to {
            pending.push((i + size, a_to, j + size, b_to));
        }
    }
    matched
}

/// Where each character of `b` occurs, leaving out the ones Python calls
/// "popular": in a long text, those filling more than 1% of it.
fn useful_positions(b: &[char]) -> HashMap<char, Vec<usize>> {
    let mut positions: HashMap<char, Vec<usize>> = HashMap::new();
    for (j, &c) in b.iter().enumerate() {
        positions.entry(c).or_default().push(j);
    }
    if b.len() >= LONG_TEXT {
        let limit = b.len() / 100 + 1;
        positions.retain(|_, found| found.len() <= limit);
    }
    positions
}

/// The longest common run inside the given ranges. The earliest in `a`, then
/// the earliest in `b`, wins a tie.
fn longest_match(
    a: &[char],
    b: &[char],
    positions: &HashMap<char, Vec<usize>>,
    lengths: &mut [usize],
    (a_from, a_to, b_from, b_to): (usize, usize, usize, usize),
) -> (usize, usize, usize) {
    let in_range = |c: char| -> &[usize] {
        let Some(found) = positions.get(&c) else {
            return &[];
        };
        let start = found.partition_point(|&j| j < b_from);
        let end = found.partition_point(|&j| j < b_to);
        &found[start..end]
    };

    let (mut best_i, mut best_j, mut best_size) = (a_from, b_from, 0);
    let mut previous: &[usize] = &[];
    for (i, &c) in a.iter().enumerate().take(a_to).skip(a_from) {
        let current = in_range(c);
        // Going backwards, `lengths[j]` still holds the previous row's value
        // when `lengths[j + 1]` is written.
        for &j in current.iter().rev() {
            lengths[j + 1] = lengths[j] + 1;
        }
        for &j in previous {
            if b[j] != c {
                lengths[j + 1] = 0;
            }
        }
        for &j in current {
            let size = lengths[j + 1];
            if size > best_size {
                (best_i, best_j, best_size) = (i + 1 - size, j + 1 - size, size);
            }
        }
        previous = current;
    }
    for &j in previous {
        lengths[j + 1] = 0;
    }

    // Popular characters could not start a match, but they can extend one.
    while best_i > a_from && best_j > b_from && a[best_i - 1] == b[best_j - 1] {
        best_i -= 1;
        best_j -= 1;
        best_size += 1;
    }
    while best_i + best_size < a_to
        && best_j + best_size < b_to
        && a[best_i + best_size] == b[best_j + best_size]
    {
        best_size += 1;
    }
    (best_i, best_j, best_size)
}

/// Python's `\w` for text. Use it in place of `\w` in translated patterns.
///
/// Rust's own `\w` also takes combining marks, and leaves out characters such
/// as `²` and `½`.
pub const WORD: &str = r"\p{L}\p{N}_";

/// Python's `\s` for text. Rust's own `\s` leaves out the four separators.
pub const SPACE: &str = r"\s\x1c-\x1f";

/// Whether Python's `\w` matches the character.
pub fn is_word(c: char) -> bool {
    static WORD_CHAR: LazyLock<Regex> = LazyLock::new(|| char_class(WORD));
    WORD_CHAR.is_match(c.encode_utf8(&mut [0; 4]))
}

/// Whether Python's `\s` matches the character.
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

#[expect(clippy::unwrap_used, reason = "the two patterns are constants")]
fn char_class(class: &str) -> Regex {
    Regex::new(&format!("^[{class}]$")).unwrap()
}

/// `str.casefold()`.
pub fn casefold(text: &str) -> String {
    caseless::default_case_fold_str(text)
}
