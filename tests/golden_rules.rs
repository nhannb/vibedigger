//! The translated rules against SoulSync's recorded answers.

use std::sync::LazyLock;

use serde_json::{Value, json};
use vibedigger::contracts::Release;
use vibedigger::rules::discography::{
    Catalogue, ReleaseKind, collapse_variants, normalize_title, same_release, sort_newest_first,
};
use vibedigger::rules::editions::{
    EditionPreference, Fit, Song, choose_editions, edition_of_files, family_key,
    without_clean_copies,
};
use vibedigger::rules::lossless::{Levels, fake_reason};
use vibedigger::rules::quality::{Quality, Target, best_first, is_upgrade};
use vibedigger::rules::recommend::{RECENCY, Seed, rank, weigh};
use vibedigger::rules::retry::{Attempt, is_due, next, wait_days};
use vibedigger::rules::verify::{Recording, Verdict, Wanted, judge, normalize, similarity};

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

const QUALITY: &str = include_str!("golden/quality.jsonl");

fn quality(given: &Value) -> Quality {
    let mut quality: Quality = serde_json::from_value(given.clone()).expect("a quality");
    quality.format = quality.format.to_lowercase();
    quality
}

fn targets(given: &Value) -> Vec<Target> {
    serde_json::from_value(given.clone()).expect("targets")
}

#[test]
fn qualities_are_ranked_as_in_soulsync() {
    check(QUALITY, "tier_score", |given| {
        quality(&given["aq"]).score().into()
    });
    check(QUALITY, "rank_candidate", |given| {
        let quality = quality(&given["aq"]);
        json!([quality.rank(&targets(&given["targets"])), quality.score()])
    });
    check(QUALITY, "filter_and_rank", |given| {
        let list = given["candidates"].as_array().expect("a list").iter();
        let candidates: Vec<Quality> = list.map(quality).collect();
        let fallback = given["fallback_enabled"].as_bool().unwrap_or(true);
        best_first(&candidates, &targets(&given["targets"]), fallback).into()
    });
    check(QUALITY, "is_upgrade", |given| {
        // SoulSync could not measure one of the files.
        if given["existing"].is_null() || given["incoming"].is_null() {
            return false.into();
        }
        let (old, new) = (quality(&given["existing"]), quality(&given["incoming"]));
        is_upgrade(&old, &new, &targets(&given["targets"])).into()
    });
}

#[test]
fn fake_lossless_files_are_found_as_in_soulsync() {
    check(QUALITY, "judge_slices", |given| {
        let parts = given["levels"].as_array().expect("a list").iter();
        let parts = parts.map(|part| Levels {
            mid: part[0].as_f64(),
            top: part[1].as_f64(),
        });
        fake_reason(&parts.collect::<Vec<_>>()).into()
    });
}

const RETRY: &str = include_str!("golden/retry.jsonl");
/// All of them are asked at 2026-12-25 12:00:00 UTC.
const NOW: i64 = 1_798_200_000;

/// SoulSync keeps an attempt as JSON text, with only these times here.
fn attempt(raw: &Value) -> Option<Attempt> {
    let raw: Value = serde_json::from_str(raw.as_str()?).ok()?;
    let at = match raw["at"].as_str()?.replace('T', " ").as_str() {
        "2026-12-25 11:59:59" => NOW - 1,
        "2026-12-18 12:00:00" => NOW - 7 * 86_400,
        "2026-12-18 12:00:01" => NOW - 7 * 86_400 + 1,
        "2026-09-01 00:00:00" => NOW - 115 * 86_400 - 43_200,
        "bad" => return None,
        other => panic!("another time: {other}"),
    };
    let file = &raw["file"];
    Some(Attempt {
        at,
        count: u32::try_from(raw["count"].as_u64()?).ok()?,
        file: file.as_i64().or_else(|| file.as_str()?.parse().ok()),
    })
}

#[test]
fn upgrades_wait_as_in_soulsync() {
    check(RETRY, "wait_days", |given| {
        let count = given["count"].as_i64().expect("a number");
        let days = given["retry_days"].as_f64().expect("a number");
        wait_days(u32::try_from(count).unwrap_or(0), days).into()
    });
    check(RETRY, "is_due", |given| {
        let days = given["retry_days"].as_f64().expect("a number");
        is_due(attempt(&given["raw"]), given["file_id"].as_i64(), days, NOW).into()
    });
    for_each(RETRY, "next_stamp", |given, answer| {
        let answer: Value = serde_json::from_str(answer.as_str().expect("text")).expect("JSON");
        let next = next(attempt(&given["raw"]), given["file_id"].as_i64(), NOW);
        assert_eq!(json!(next.count), answer["count"], "{given}");
        assert_eq!(json!(next.file), answer["file"], "{given}");
    });
}

/// Some scores are numbers that JSON has no form for.
static VERIFY: LazyLock<String> = LazyLock::new(|| {
    include_str!("golden/verify.jsonl")
        .replace(":Infinity", ":\"inf\"")
        .replace(":NaN", ":\"NaN\"")
});

#[test]
fn names_are_compared_as_in_soulsync() {
    check(&VERIFY, "verify_normalize", |given| {
        normalize(given["text"].as_str().unwrap_or_default()).into()
    });
    check(&VERIFY, "verify_similarity", |given| {
        let text = |key: &str| given[key].as_str().unwrap_or_default();
        similarity(text("a"), text("b")).into()
    });
}

/// A number, or one of those that JSON has no form for.
fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok())
}

fn texts(value: &Value) -> Vec<String> {
    let texts = value.as_array().into_iter().flatten();
    texts.filter_map(Value::as_str).map(str::to_owned).collect()
}

#[test]
fn sounds_are_judged_as_in_soulsync() {
    for_each(&VERIFY, "evaluate", |given, answer| {
        // Not in use here: asking for another version than the title says.
        if !given["accept_version"].is_null() {
            return;
        }
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        let list = given["recordings"].as_array().expect("a list").iter();
        let recordings: Vec<Recording> = list
            .map(|one| Recording {
                id: text(&one["mbid"]),
                title: text(&one["title"]),
                artist: text(&one["artist"]),
                score: number(&one["score"]),
                seconds: number(&one["duration"]).or(number(&one["length"])),
                other_titles: texts(&one["alternate_titles"]),
                aliases: texts(&one["alias_titles"]),
            })
            .collect();
        let (title, artist) = (
            text(&given["expected_title"]),
            text(&given["expected_artist"]),
        );
        let wanted = Wanted {
            title: &title,
            artist: &artist,
            artist_aliases: &texts(&given["aliases_provider"]),
            seconds: number(&given["expected_duration_s"]),
            file_seconds: number(&given["file_duration_s"]),
        };
        let score = number(&given["fingerprint_score"]).expect("a score");
        let ours = judge(&wanted, &recordings, score);
        let verdict = match ours.verdict {
            Verdict::Pass => "pass",
            Verdict::Unsure => "skip",
            Verdict::Fail => "fail",
        };
        assert_eq!(verdict, answer["decision"], "{given} {answer} {ours:?}");
        assert_eq!(json!(ours.title), answer["matched_title"], "{given}");
        assert_eq!(json!(ours.artist), answer["matched_artist"], "{given}");
        assert_eq!(json!(ours.title_fit), answer["title_sim"], "{given}");
        assert_eq!(json!(ours.artist_fit), answer["artist_sim"], "{given}");
    });
}

const RECOMMEND: &str = include_str!("golden/recommend.jsonl");

#[test]
fn artists_are_recommended_as_in_soulsync() {
    let seeds = |given: &Value| -> Vec<Seed> {
        let seeds = given.as_array().expect("a list").iter();
        let read = seeds.map(|seed| Seed {
            name: seed["name"].as_str().unwrap_or_default().to_owned(),
            weight: seed["weight"].as_f64().unwrap_or(1.0),
        });
        read.collect()
    };
    for_each(RECOMMEND, "weight_seeds", |given, answer| {
        // Not in use here: artists that the user marked as favourites.
        if !given["favorites"].is_null() {
            return;
        }
        let all = given["top_artists"].as_array().into_iter().flatten();
        let all: Vec<(String, u64)> = all
            .map(|one| {
                let name = one["name"].as_str().unwrap_or_default().to_owned();
                let plays = one["play_count"].as_u64().or(one["weight"].as_u64());
                (name, plays.unwrap_or(1))
            })
            .collect();
        let recent = given["recent_play_counts"]
            .as_object()
            .into_iter()
            .flatten();
        let recent: Vec<(String, u64)> = recent
            .map(|(name, plays)| (name.clone(), plays.as_u64().unwrap_or(0)))
            .collect();
        let recency = given["recency_factor"].as_f64().unwrap_or(RECENCY);
        // The order of the recent artists was lost in reading them here.
        let sorted = |mut seeds: Vec<Seed>| {
            seeds.sort_by(|a, b| a.name.cmp(&b.name));
            seeds
        };
        let ours = weigh(&all, &recent, recency);
        assert_eq!(sorted(ours), sorted(seeds(answer)), "{given}");
    });
    for_each(RECOMMEND, "rank_artists", |given, answer| {
        // Not in use here: needing several seeds for one suggestion.
        if given["min_seed_count"].as_u64().is_some_and(|n| n > 1) {
            return;
        }
        let seeds = seeds(&given["seeds"]);
        let similar: Vec<Vec<(String, f64)>> = seeds
            .iter()
            .map(|seed| {
                let list = &given["similars_by_seed"][seed.name.trim().to_lowercase()];
                let list = list.as_array().into_iter().flatten();
                let read = list.map(|one| {
                    let name = one["name"].as_str().unwrap_or_default().to_owned();
                    (name, one["score"].as_f64().unwrap_or(1.0))
                });
                read.collect()
            })
            .collect();
        let limit = given["limit"].as_u64().unwrap_or(30) as usize;
        let known = texts(&given["owned_artist_names"]);
        let ours = rank(&seeds, &similar, &known, limit);
        let ours: Vec<Value> = ours
            .into_iter()
            .map(|one| {
                let names: Vec<&String> = one.seeds.iter().map(|(name, _)| name).collect();
                let shares: serde_json::Map<String, Value> = { one.seeds.iter() }
                    .map(|(n, share)| (n.clone(), (*share).into()))
                    .collect();
                json!({
                    "name": one.name, "score": one.score, "seed_count": names.len(),
                    "seeds": names, "seed_scores": shares,
                })
            })
            .collect();
        assert_eq!(json!(ours), *answer, "{given}");
    });
}
