//! The names in an artist credit such as "Jéja, Cartoon & Daniel Levi", from
//! SoulSync's `core/matching/artist_credit.py`.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use super::text::{casefold, is_space, pattern};

/// How sure it is that a separator stands between two names.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Strength {
    Slash,
    /// "&", "and", "with", which bands also have in their names.
    Joint,
    Comma,
    Guest,
    Hard,
}

struct Credit {
    names: Vec<String>,
    /// What stands after each name but the last.
    separators: Vec<(Strength, String)>,
}

/// The names in a credit. A run that spells `known` stays one name, so "Above
/// & Beyond, Mat Zo" is two names when "Above & Beyond" is known.
pub fn names(credit: &str, known: Option<&str>) -> Vec<String> {
    let Credit {
        mut names,
        mut separators,
    } = split(credit);
    let known = known.map(key).filter(|known| !known.is_empty());
    if let Some(known) = known
        && names.len() > 1
    {
        let mut joined = Vec::new();
        let mut from = 0;
        while from < names.len() {
            let sure = (from..separators.len()).find(|&i| separators[i].0 >= Strength::Guest);
            let last = sure.unwrap_or(names.len() - 1);
            let run = (from..=last)
                .rev()
                .find(|&to| key(&join(&names, &separators, from, to)) == known);
            let to = run.unwrap_or(from);
            joined.push(join(&names, &separators, from, to));
            from = to + 1;
        }
        names = joined;
        separators = Vec::new();
    }
    if !separators.is_empty() {
        // A written-out "and" stays inside a name.
        let mut merged = vec![names[0].clone()];
        for ((_, text), name) in separators.iter().zip(&names[1..]) {
            match merged.last_mut() {
                Some(last) if casefold(text.trim()) == "and" => {
                    last.push_str(text);
                    last.push_str(name);
                }
                _ => merged.push(name.clone()),
            }
        }
        names = merged;
    }
    static DASH: LazyLock<Regex> = LazyLock::new(|| pattern(r"^-\s+|\s+-$"));
    let mut seen = HashSet::new();
    names
        .iter()
        .map(|name| DASH.replace_all(name.trim(), "").trim().to_owned())
        .filter(|name| !key(name).is_empty() && seen.insert(key(name)))
        .collect()
}

fn split(credit: &str) -> Credit {
    static SEPARATOR: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)(?P<hard>\s*[;；]\s*|\s+[|｜/／]\s+)|(?P<guest>\s+(?:feat\.?|ft\.?|featuring)\s+|\s+(?-i:x)\s+|\s*×\s*)|(?P<link>\s+(?:with|w/|vs\.?|pres\.|presents|meets)\s+)|(?P<comma>\s*[,，、]\s*)|(?P<amp>\s*[&＆]\s*|\s+and\s+|\s*\+\s*)|(?P<slash>[/／])",
        )
    });
    let text = one_line(credit);
    let mut names: Vec<String> = Vec::new();
    let mut separators = Vec::new();
    let mut pending: Option<(Strength, String)> = None;
    // A separator before any name is part of it: "+44".
    let mut lead = String::new();
    let mut from = 0;
    let missing = || (Strength::Joint, " ".to_owned());
    for found in SEPARATOR.captures_iter(&text) {
        let all = found.get_match();
        let mut piece = text[from..all.start()].trim().to_owned();
        from = all.end();
        if names.is_empty() && piece.is_empty() {
            lead.push_str(all.as_str());
            continue;
        }
        if !lead.is_empty() && !piece.is_empty() {
            piece = (std::mem::take(&mut lead) + &piece).trim().to_owned();
        }
        if !piece.is_empty() {
            if !names.is_empty() {
                separators.push(pending.take().unwrap_or_else(missing));
            }
            names.push(piece);
            pending = None;
        }
        let strength = if found.name("hard").is_some() {
            Strength::Hard
        } else if found.name("guest").is_some() {
            Strength::Guest
        } else if found.name("comma").is_some() {
            Strength::Comma
        } else if found.name("slash").is_some() {
            Strength::Slash
        } else {
            Strength::Joint
        };
        // The stronger one counts where two meet, as in "A, & B".
        if pending.as_ref().is_none_or(|(other, _)| strength > *other) {
            pending = Some((strength, all.as_str().to_owned()));
        }
    }
    let tail = text[from..].trim();
    if !tail.is_empty() {
        if !names.is_empty() {
            separators.push(pending.unwrap_or_else(missing));
        }
        names.push((lead + tail).trim().to_owned());
    }
    Credit { names, separators }
}

fn join(names: &[String], separators: &[(Strength, String)], from: usize, to: usize) -> String {
    let mut text = names[from].clone();
    for i in from..to {
        text.push_str(&separators[i].1);
        text.push_str(&names[i + 1]);
    }
    text.trim().to_owned()
}

fn one_line(text: &str) -> String {
    let words = text.split(is_space).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join(" ")
}

fn key(name: &str) -> String {
    static COMMA: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*,\s*"));
    let folded: String = name
        .chars()
        .map(|c| match c {
            'º' | '˚' => '°',
            '\u{2010}'..='\u{2013}' | '−' | '﹣' | '－' => '-',
            '‘' | '’' | '‛' | 'ʼ' | '′' | '＇' => '\'',
            '“' | '”' | '‟' | '″' | '＂' => '"',
            c => c,
        })
        .collect();
    casefold(&one_line(&COMMA.replace_all(&folded, ", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_split_into_names() {
        for (credit, known, expected) in [
            (
                "Jéja, Cartoon & Daniel Levi",
                None,
                vec!["Jéja", "Cartoon", "Daniel Levi"],
            ),
            (
                "Daft Punk feat. Pharrell",
                None,
                vec!["Daft Punk", "Pharrell"],
            ),
            ("Lil Nas X", None, vec!["Lil Nas X"]),
            ("Penny and Sparrow", None, vec!["Penny and Sparrow"]),
            (
                "Above & Beyond, Mat Zo",
                Some("above & beyond"),
                vec!["Above & Beyond", "Mat Zo"],
            ),
            ("+44", None, vec!["+44"]),
            ("A, & B, a", None, vec!["A", "B"]),
            ("", None, vec![]),
        ] {
            assert_eq!(names(credit, known), expected, "{credit}");
        }
    }
}
