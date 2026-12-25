//! Where a song's file belongs, from a template such as
//! `{artist}/{year} - {album}/{disc}-{track} {title}`.

pub const DEFAULT: &str = "{artist}/{year} - {album}/{disc}-{track} {title}";
const FIELDS: [&str; 6] = ["artist", "album", "year", "disc", "track", "title"];
/// File systems allow 255 bytes. This leaves room for an ending and a "(2)".
const LONGEST_NAME: usize = 200;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names<'a> {
    /// The album's artist.
    pub artist: &'a str,
    pub album: &'a str,
    pub year: Option<&'a str>,
    pub disc: u32,
    pub number: Option<u32>,
    pub title: &'a str,
}

/// Why a template cannot be used.
pub fn problem(template: &str) -> Option<String> {
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let Some(end) = rest[start..].find('}') else {
            return Some("A { has no matching }.".into());
        };
        let field = &rest[start + 1..start + end];
        if !FIELDS.contains(&field) {
            return Some(format!(
                "There is no {{{field}}}. Use {{{}}}.",
                FIELDS.join("}, {")
            ));
        }
        rest = &rest[start + end + 1..];
    }
    let file = template.rsplit('/').next().unwrap_or_default();
    if !file.contains("{title}") {
        return Some("The file name needs a {title}, or songs would share a name.".into());
    }
    if template.split('/').any(|part| part.trim().is_empty()) {
        return Some("A folder name is empty.".into());
    }
    None
}

/// The path without an ending, relative to the music folder.
pub fn path(template: &str, names: &Names<'_>) -> String {
    let parts = template.split('/').map(|part| {
        let mut part = part.to_owned();
        if names.year.is_none() {
            // "{year} - {album}" without a year is just the album.
            for joint in [" - ", " ", "-", ""] {
                part = part.replace(&format!("{{year}}{joint}"), "");
            }
            part = part.replace("()", "").replace("[]", "");
        }
        if names.number.is_none() {
            for joint in [" - ", ". ", " ", "-", ""] {
                part = part.replace(&format!("{{disc}}-{{track}}{joint}"), "");
                part = part.replace(&format!("{{track}}{joint}"), "");
            }
        }
        let disc = names.disc.to_string();
        let number = names.number.map(|n| format!("{n:02}")).unwrap_or_default();
        // In one pass, because a title can hold "{year}".
        let mut filled = String::new();
        let mut rest = part.as_str();
        while let Some(start) = rest.find('{') {
            filled.push_str(&rest[..start]);
            let end = rest[start..]
                .find('}')
                .map_or(rest.len(), |end| start + end);
            filled.push_str(match rest.get(start + 1..end).unwrap_or_default() {
                "artist" => names.artist,
                "album" => names.album,
                "year" => names.year.unwrap_or_default(),
                "disc" => &disc,
                "track" => &number,
                "title" => names.title,
                _ => "",
            });
            rest = rest.get(end + 1..).unwrap_or_default();
        }
        filled.push_str(rest);
        safe_name(&filled)
    });
    parts.collect::<Vec<_>>().join("/")
}

/// A name that Linux, Windows and network shares all accept.
pub fn safe_name(name: &str) -> String {
    let plain: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let mut end = plain.len().min(LONGEST_NAME);
    while !plain.is_char_boundary(end) {
        end -= 1;
    }
    // Windows drops dots and spaces at the end. A dot at the start hides the
    // file, also from the scan.
    let name = plain[..end].trim().trim_end_matches(['.', ' ']);
    match name.strip_prefix('.') {
        _ if name.is_empty() => "_".into(),
        Some(rest) => format!("_{rest}"),
        None => name.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sexy_boy() -> Names<'static> {
        Names {
            artist: "Air",
            album: "Moon Safari",
            year: Some("1998"),
            disc: 1,
            number: Some(2),
            title: "Sexy Boy",
        }
    }

    #[test]
    fn fills_the_template() {
        let names = sexy_boy();
        assert_eq!(
            path(DEFAULT, &names),
            "Air/1998 - Moon Safari/1-02 Sexy Boy"
        );
        let unknown = Names {
            year: None,
            number: None,
            title: "{year}",
            ..names
        };
        assert_eq!(path(DEFAULT, &unknown), "Air/Moon Safari/{year}");
        let other = "{artist}/{album} ({year})/{track}. {title}";
        assert_eq!(path(other, &unknown), "Air/Moon Safari/{year}");
    }

    #[test]
    fn names_are_safe_and_stay_inside_the_folder() {
        let names = Names {
            artist: "AC/DC",
            album: "...",
            title: "../../etc: passwd?",
            ..sexy_boy()
        };
        assert_eq!(
            path(DEFAULT, &names),
            "AC_DC/1998 -/1-02 .._.._etc_ passwd_"
        );
        assert_eq!(safe_name(".hidden"), "_hidden");
        assert_eq!(safe_name(".."), "_");
        assert_eq!(safe_name(&"ß".repeat(300)).len(), 200);
    }

    #[test]
    fn bad_templates_are_explained() {
        assert_eq!(problem(DEFAULT), None);
        for bad in ["{artist}/{album}", "{title", "{genre}/{title}", "/{title}"] {
            assert!(problem(bad).is_some(), "{bad}");
        }
    }
}
