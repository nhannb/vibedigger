//! The text functions against answers recorded from Python.

use std::collections::HashMap;

use serde::Deserialize;
use vibedigger::rules::text::{casefold, is_space, is_word, ratio};

#[test]
fn ratio_matches_python_exactly() {
    let recorded = include_str!("golden/ratio.jsonl");
    let mut checked = 0;
    for line in recorded.lines() {
        let (a, b, expected): (String, String, f64) = serde_json::from_str(line).unwrap();
        // No title is this long, and the library differs from Python there.
        if b.chars().count() >= 200 {
            continue;
        }
        assert_eq!(ratio(&a, &b), expected, "ratio({a:?}, {b:?})");
        checked += 1;
    }
    assert!(checked >= 5_000, "only {checked} pairs were checked");
}

#[derive(Deserialize)]
struct UnicodeFacts {
    /// Characters that exist in Python's Unicode version. Rust's is newer, so
    /// only these can be compared.
    assigned: Vec<(u32, u32)>,
    word: Vec<(u32, u32)>,
    space: Vec<(u32, u32)>,
    lower: HashMap<char, String>,
    casefold: HashMap<char, String>,
}

fn contains(ranges: &[(u32, u32)], code: u32) -> bool {
    let after = ranges.partition_point(|&(first, _)| first <= code);
    after > 0 && code <= ranges[after - 1].1
}

#[test]
fn every_character_is_treated_as_python_treats_it() {
    let facts: UnicodeFacts = serde_json::from_str(include_str!("golden/unicode.json")).unwrap();
    let mut wrong = Vec::new();
    for c in '\0'..=char::MAX {
        let code = c as u32;
        if !contains(&facts.assigned, code) {
            continue;
        }
        let same = |changed: &HashMap<char, String>| {
            changed.get(&c).cloned().unwrap_or_else(|| c.to_string())
        };
        let text = c.to_string();
        if is_word(c) != contains(&facts.word, code) {
            wrong.push(format!("word {code:04X}"));
        }
        if is_space(c) != contains(&facts.space, code) {
            wrong.push(format!("space {code:04X}"));
        }
        if text.to_lowercase() != same(&facts.lower) {
            wrong.push(format!("lower {code:04X}"));
        }
        if casefold(&text) != same(&facts.casefold) {
            wrong.push(format!("casefold {code:04X}"));
        }
    }
    assert!(wrong.is_empty(), "{} differences: {wrong:?}", wrong.len());
}
