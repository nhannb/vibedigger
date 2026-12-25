//! The translated rules against SoulSync's recorded answers.

use serde_json::Value;
use vibedigger::rules::discography::{ReleaseKind, normalize_title};

/// Checks every recorded call of one rule.
fn check(answers: &str, rule: &str, run: impl Fn(&Value) -> Value) {
    let mut checked = 0;
    for line in answers.lines() {
        let case: Value = serde_json::from_str(line).expect("answers are JSON");
        if case["fn"] != rule {
            continue;
        }
        assert_eq!(run(&case["in"]), case["out"], "{rule} with {}", case["in"]);
        checked += 1;
    }
    assert!(checked > 0, "no answers were recorded for {rule}");
}

const DISCOGRAPHY: &str = include_str!("golden/discography.jsonl");

#[test]
fn titles_are_normalized_as_in_soulsync() {
    check(DISCOGRAPHY, "normalize_title", |given| {
        normalize_title(given["title"].as_str().unwrap_or_default()).into()
    });
}

#[test]
fn release_types_are_read_as_in_soulsync() {
    check(DISCOGRAPHY, "map_release_group_type", |given| {
        let secondary: Vec<&str> = given["secondary_types"]
            .as_array()
            .map(|types| types.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let primary = given["primary_type"].as_str().unwrap_or_default();
        ReleaseKind::from_types(primary, &secondary).as_str().into()
    });
}
