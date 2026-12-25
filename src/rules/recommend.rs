//! Artists you may like, from SoulSync's
//! `core/discovery/listening_recommendations.py`.

use std::collections::{HashMap, HashSet};

/// An artist you play, and how much that counts.
#[derive(Debug, Clone, PartialEq)]
pub struct Seed {
    pub name: String,
    pub weight: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recommendation {
    pub name: String,
    pub score: f64,
    /// Who led to it, in the order of the seeds, each with its share of the
    /// score.
    pub seeds: Vec<(String, f64)>,
}

/// How far recent plays lean the weights: 1.5 to 0.8, about two thirds.
pub const RECENCY: f64 = 1.5;
const LIFETIME: f64 = 0.8;

/// Weighs artists by all plays and by recent plays. Ten times the plays count
/// about three times as much, so that a few favourites do not decide it all.
pub fn weigh(all: &[(String, u64)], recent: &[(String, u64)], recency: f64) -> Vec<Seed> {
    let mut order: Vec<(String, String)> = Vec::new();
    let mut lifetime: HashMap<String, f64> = HashMap::new();
    for (name, plays) in all {
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        // No count means one play.
        lifetime.insert(key(name), (*plays).max(1) as f64);
        order.push((key(name), name.to_owned()));
    }
    if recency <= 0.0 {
        let seeds = order.into_iter().map(|(key, name)| Seed {
            weight: lifetime[&key],
            name,
        });
        return seeds.collect();
    }
    let mut lately: HashMap<String, f64> = HashMap::new();
    for (name, plays) in recent {
        let key = key(name);
        if key.is_empty() {
            continue;
        }
        *lately.entry(key.clone()).or_default() += *plays as f64;
        if *plays > 0 && !lifetime.contains_key(&key) {
            lifetime.insert(key.clone(), 0.0);
            order.push((key, name.trim().to_owned()));
        }
    }
    let largest = |plays: &HashMap<String, f64>| plays.values().copied().fold(0.0, f64::max);
    let most = Some(largest(&lifetime)).filter(|&n| n > 0.0).unwrap_or(1.0);
    let most_lately = largest(&lately);
    let recent_part = if most_lately > 0.0 {
        recency / (recency + LIFETIME)
    } else {
        0.0
    };
    let seeds = order.into_iter().map(|(key, name)| {
        let ever = (lifetime[&key] / most).sqrt();
        let now = match lately.get(&key) {
            Some(plays) if most_lately > 0.0 => (plays / most_lately).sqrt(),
            _ => 0.0,
        };
        let weight = 100.0 * ((1.0 - recent_part) * ever + recent_part * now);
        Seed {
            name,
            weight: round(weight, 4),
        }
    });
    seeds.filter(|seed| seed.weight > 0.0).collect()
}

/// Ranks the artists that are similar to the seeds. `similar` has a list of
/// names and scores for each seed, in the same order as `seeds`. Artists in
/// `known` are left out, and so are the seeds.
pub fn rank(
    seeds: &[Seed],
    similar: &[Vec<(String, f64)>],
    known: &[String],
    limit: usize,
) -> Vec<Recommendation> {
    struct Row {
        name: String,
        score: f64,
        /// The place of the seed, and what it added.
        seeds: Vec<(usize, f64)>,
    }
    let left_out: HashSet<String> = known
        .iter()
        .map(|name| key(name))
        .chain(seeds.iter().map(|seed| key(&seed.name)))
        .collect();
    let mut rows: Vec<Row> = Vec::new();
    let mut places: HashMap<String, usize> = HashMap::new();
    for (s, (seed, similar)) in seeds.iter().zip(similar).enumerate() {
        let weight = positive(seed.weight);
        for (name, likeness) in similar {
            let key = key(name);
            if key.is_empty() || left_out.contains(&key) {
                continue;
            }
            let place = *places.entry(key).or_insert_with(|| {
                rows.push(Row {
                    name: name.trim().to_owned(),
                    score: 0.0,
                    seeds: Vec::new(),
                });
                rows.len() - 1
            });
            let part = weight * positive(*likeness);
            let row = &mut rows[place];
            row.score += part;
            match row.seeds.iter_mut().find(|(other, _)| *other == s) {
                Some((_, sum)) => *sum += part,
                None => row.seeds.push((s, part)),
            }
        }
    }
    let mut ranked: Vec<Recommendation> = rows
        .into_iter()
        .map(|row| Recommendation {
            seeds: row
                .seeds
                .iter()
                .map(|&(s, part)| (seeds[s].name.trim().to_owned(), round(part / row.score, 4)))
                .collect(),
            score: round(row.score, 6),
            name: row.name,
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then(b.seeds.len().cmp(&a.seeds.len()))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    ranked.truncate(limit);
    ranked
}

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// A missing number counts in full.
fn positive(value: f64) -> f64 {
    if value > 0.0 { value } else { 1.0 }
}

/// Python's `round`.
#[expect(clippy::unwrap_used, reason = "a printed number is a number")]
fn round(value: f64, digits: usize) -> f64 {
    format!("{value:.digits$}").parse().unwrap()
}
