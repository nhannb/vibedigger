//! The translated rules against SoulSync's recorded answers.

use serde_json::{Value, json};
use vibedigger::contracts::Release;
use vibedigger::rules::discography::{
    Catalogue, ReleaseKind, collapse_variants, normalize_title, same_release, sort_newest_first,
};
use vibedigger::rules::editions::{
    EditionPreference, Fit, Song, choose_editions, edition_of_files, family_key,
    without_clean_copies,
};

/// Goes through every recorded call of one rule, with its answer.
fn for_each(answers: &str, rule: &str, mut run: impl FnMut(&Value, &Value)) {
    let mut checked = 0;
    for line in answers.lines() {
        let case: Value = serde_json::from_str(line).expect("answers are JSON");
        if case["fn"] != rule {
            continue;
        }
        run(&case["in"], &case["out"]);
        checked += 1;
    }
    assert!(checked > 0, "no answers were recorded for {rule}");
}

/// Checks a rule that answers with plain JSON.
fn check(answers: &str, rule: &str, run: impl Fn(&Value) -> Value) {
    for_each(answers, rule, |given, answer| {
        assert_eq!(run(given), *answer, "{rule} with {given}");
    });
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

/// A release as SoulSync's functions take it. They read several names for one
/// field.
fn release(card: &Value, id: &str) -> Release {
    let text = |keys: &[&str]| keys.iter().find_map(|key| card[key].as_str());
    let mut date = text(&["release_date"]).unwrap_or_default().to_owned();
    let year = match &card["year"] {
        Value::Number(year) => year.to_string(),
        year => year.as_str().unwrap_or_default().to_owned(),
    };
    if !date.starts_with(&year) {
        date = year;
    }
    let tracks = ["track_count", "total_tracks", "tracks"];
    Release {
        source: card["gap_source"].as_str().unwrap_or_default().to_owned(),
        id: id.to_owned(),
        title: text(&["name", "title"])
            .or(card["album"]["name"].as_str())
            .unwrap_or_default()
            .to_owned(),
        kind: match text(&["album_type"]) {
            Some("ep") => ReleaseKind::Ep,
            Some("single") => ReleaseKind::Single,
            Some("compilation") => ReleaseKind::Compilation,
            _ => ReleaseKind::Album,
        },
        date: Some(date),
        tracks: tracks
            .iter()
            .find_map(|key| card[key].as_u64())
            .and_then(|n| u32::try_from(n).ok()),
        explicit: ["explicit", "is_explicit"]
            .iter()
            .find_map(|key| card[key].as_bool().or(card[key].as_u64().map(|n| n != 0))),
        cover_url: None,
        also: Vec::new(),
    }
}

/// The releases, each with its place in the list as its id.
fn numbered(cards: &Value) -> Vec<Release> {
    let cards = cards.as_array().expect("a list").iter();
    cards
        .enumerate()
        .map(|(i, card)| release(card, &i.to_string()))
        .collect()
}

/// The places in the input of the releases that came out. SoulSync returns
/// the same releases, so equal ones cannot be told apart and do not need to be.
fn assert_same_releases(given: &Value, ours: &[Release], theirs: &Value, rule: &str) {
    let given = given.as_array().expect("a list");
    let ours: Vec<&Value> = ours
        .iter()
        .map(|release| &given[release.id.parse::<usize>().expect("a place")])
        .collect();
    let theirs: Vec<&Value> = theirs.as_array().expect("a list").iter().collect();
    assert_eq!(ours, theirs, "{rule}");
}

#[test]
fn the_same_release_is_recognised_as_in_soulsync() {
    check(DISCOGRAPHY, "same_release", |given| {
        same_release(&release(&given["a"], ""), &release(&given["b"], "")).into()
    });
}

#[test]
fn variants_collapse_and_sort_as_in_soulsync() {
    for_each(DISCOGRAPHY, "collapse_variants", |given, answer| {
        let cards = &given["releases"];
        let ours = collapse_variants(numbered(cards));
        assert_same_releases(cards, &ours, answer, "collapse_variants");
    });
    for_each(DISCOGRAPHY, "sort_releases", |given, answer| {
        let cards = &given["releases"];
        let mut ours = numbered(cards);
        sort_newest_first(&mut ours);
        assert_same_releases(cards, &ours, answer, "sort_releases");
    });
}

#[test]
fn gaps_are_filled_as_in_soulsync() {
    let catalogue = |groups: &Value, source: &str| {
        let group = |name: &str| {
            let cards = groups[name].as_array().into_iter().flatten();
            let read = cards.map(|card| Release {
                source: card["gap_source"].as_str().unwrap_or(source).to_owned(),
                ..release(card, card["id"].as_str().unwrap_or_default())
            });
            read.collect()
        };
        Catalogue {
            albums: group("albums"),
            eps: group("eps"),
            singles: group("singles"),
        }
    };
    for_each(DISCOGRAPHY, "gap_fill_buckets", |given, answer| {
        let sources = given["source_order"].as_array().expect("a list").iter();
        let others: Vec<Catalogue> = sources
            .filter_map(Value::as_str)
            .map(|source| catalogue(&given["others"][source], source))
            .collect();
        assert_eq!(
            catalogue(&given["base"], "").gaps(&others),
            catalogue(answer, ""),
            "gap_fill_buckets with {given}"
        );
    });
}

#[test]
fn release_types_are_guessed_as_in_soulsync() {
    let number = |value: &Value| -> u64 {
        let text = value.as_str().and_then(|text| text.parse().ok());
        value.as_u64().or(text).unwrap_or(0)
    };
    let count = |value: &Value| u32::try_from(number(value)).expect("a small number");
    check(DISCOGRAPHY, "release_type_from_shape", |given| {
        let kind =
            ReleaseKind::from_shape(count(&given["track_count"]), number(&given["total_ms"]));
        kind.as_str().into()
    });
    check(DISCOGRAPHY, "itunes_release_type", |given| {
        let kind = ReleaseKind::from_itunes(
            given["collection_name"].as_str().unwrap_or_default(),
            given["collection_type"].as_str().unwrap_or_default(),
            count(&given["track_count"]),
            number(&given["total_ms"]),
        );
        kind.as_str().into()
    });
}

const EDITIONS: &str = include_str!("golden/editions.jsonl");

#[test]
fn editions_are_grouped_and_chosen_as_in_soulsync() {
    check(EDITIONS, "edition_group_key", |given| {
        family_key(given["album_name"].as_str().unwrap_or_default()).into()
    });
    check(EDITIONS, "drop_clean_twins", |given| {
        without_clean_copies(&numbered(&given["releases"])).into()
    });
    check(EDITIONS, "reduce_edition_group", |given| {
        let preference = match given["preference"].as_str() {
            Some("one_complete") => EditionPreference::OneComplete,
            Some("one_standard") => EditionPreference::OneStandard,
            _ => EditionPreference::All,
        };
        let prefer_explicit = given["prefer_explicit"].as_bool().unwrap_or(true);
        choose_editions(&numbered(&given["releases"]), preference, prefer_explicit).into()
    });
}

fn songs(list: &Value) -> Vec<Song> {
    let songs = list.as_array().into_iter().flatten();
    songs
        .map(|song| Song {
            title: song["title"].as_str().unwrap_or_default().to_owned(),
            duration_ms: song["duration_ms"].as_u64(),
        })
        .collect()
}

/// Python's `round`.
fn rounded(value: f64, digits: usize) -> f64 {
    format!("{value:.digits$}").parse().expect("a number")
}

#[test]
fn the_edition_of_files_is_found_as_in_soulsync() {
    check(EDITIONS, "score_release_detail", |given| {
        let (files, edition) = (
            songs(&given["file_tracks"]),
            songs(&given["release_tracks"]),
        );
        let fit = Fit::new(&files, &edition);
        json!({
            "score": rounded(fit.score(), 4),
            "count_fit": rounded(fit.count, 3),
            "duration_fit": fit.length.map(|fit| rounded(fit, 3)),
            "title_fit": fit.title.map(|fit| rounded(fit, 3)),
            "release_track_count": edition.len(),
            "file_track_count": files.len(),
        })
    });
    for_each(EDITIONS, "pick_canonical_release", |given, answer| {
        // Not in use here: the limit is always SoulSync's usual one.
        if !given["min_score"].is_null() {
            return;
        }
        let candidates = given["candidates"].as_array().expect("a list").iter();
        let editions: Vec<_> = candidates.map(|one| songs(&one["tracks"])).collect();
        let found = edition_of_files(&songs(&given["file_tracks"]), &editions);
        assert_eq!(json!(found.map(|(i, _)| i)), answer["index"], "{given}");
        if let Some((_, score)) = found {
            assert_eq!(json!(score), answer["score"], "{given}");
        }
    });
}
