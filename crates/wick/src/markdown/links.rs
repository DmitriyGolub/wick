//! Addresses and file paths in plain text, made into hyperlinks: a bare `https://` address,
//! and a path such as `src/main.rs:12` that exists here, which opens as a `file://` link.

use std::path::{Path, PathBuf};

use super::Look;

const TRIMMED: &[char] = &[
    '(', ')', '[', ']', '{', '}', '<', '>', ',', ';', '"', '\'', '`',
];

/// The runs with every address and existing path in plain or code text cut out and preceded by
/// a link target.
pub fn find_in(runs: Vec<(String, Look)>, base: &Path) -> Vec<(String, Look)> {
    let mut output = Vec::with_capacity(runs.len());
    for (text, look) in runs {
        if !matches!(look, Look::Plain | Look::Code) {
            output.push((text, look));
            continue;
        }
        let mut rest = text.as_str();
        while let Some((start, end, target)) = next_link(rest, look, base) {
            if start > 0 {
                output.push((rest[..start].to_owned(), look));
            }
            output.push((target, Look::Target));
            let shown = if look == Look::Code { look } else { Look::Link };
            output.push((rest[start..end].to_owned(), shown));
            rest = &rest[end..];
        }
        if !rest.is_empty() {
            output.push((rest.to_owned(), look));
        }
    }
    output
}

/// Every address and existing file `text` names, in order and once each: `https://` addresses
/// as they are, files as full paths.
pub fn targets(text: &str, base: &Path) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while let Some((_, end, target)) = next_link(rest, Look::Plain, base) {
            let target = target
                .strip_prefix("file://")
                .map_or(target.clone(), |path| {
                    path.replace("%20", " ")
                        .replace("%23", "#")
                        .replace("%3F", "?")
                        .replace("%25", "%")
                });
            if !found.contains(&target) {
                found.push(target);
            }
            rest = &rest[end..];
        }
    }
    found
}

/// The first link in `text`: where it starts and ends, and where it goes.
fn next_link(text: &str, look: Look, base: &Path) -> Option<(usize, usize, String)> {
    let mut offset = 0;
    for word in text.split_inclusive(char::is_whitespace) {
        let bare = word.trim_end();
        let lead = bare.len() - bare.trim_start_matches(TRIMMED).len();
        let core = bare
            .trim_start_matches(TRIMMED)
            .trim_end_matches(|character| {
                TRIMMED.contains(&character) || ['.', ':', '!', '?'].contains(&character)
            });
        let start = offset + lead;
        let end = start + core.len();
        offset += word.len();
        if core.starts_with("https://") || core.starts_with("http://") {
            if look == Look::Plain && core.len() > "https://".len() {
                return Some((start, end, core.to_owned()));
            }
            continue;
        }
        if let Some(path) = existing_path(core, base) {
            return Some((start, end, file_url(&path)));
        }
    }
    None
}

/// The file `text` names, with a `:line` or `:line:column` after it allowed, when it exists.
fn existing_path(text: &str, base: &Path) -> Option<PathBuf> {
    let looks_like_path = text.contains('/')
        || text
            .rsplit_once('.')
            .is_some_and(|(name, extension)| !name.is_empty() && is_extension(extension));
    if !looks_like_path || text.contains("://") || text.len() > 300 {
        return None;
    }
    let mut path = text;
    for _ in 0..2 {
        if let Some((front, number)) = path.rsplit_once(':')
            && !number.is_empty()
            && number.chars().all(|character| character.is_ascii_digit())
        {
            path = front;
        }
    }
    let path = path.strip_prefix("./").unwrap_or(path);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let full = if let (Some(rest), Some(home)) = (path.strip_prefix("~/"), home) {
        home.join(rest)
    } else if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        base.join(path)
    };
    full.exists().then_some(full)
}

fn is_extension(text: &str) -> bool {
    (1..=5).contains(&text.len())
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric())
        && text
            .chars()
            .any(|character| character.is_ascii_alphabetic())
}

/// A `file://` address with the characters that would end or break it escaped.
fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for character in path.to_string_lossy().chars() {
        match character {
            ' ' => url.push_str("%20"),
            '#' => url.push_str("%23"),
            '?' => url.push_str("%3F"),
            '%' => url.push_str("%25"),
            _ => url.push(character),
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(text: &str, look: Look, base: &Path) -> Vec<(String, Look)> {
        find_in(vec![(text.to_owned(), look)], base)
    }

    #[test]
    fn bare_addresses_become_links_without_their_punctuation() {
        let found = links("see (https://a.example/x).", Look::Plain, Path::new("/"));
        assert_eq!(
            found,
            [
                ("see (".to_owned(), Look::Plain),
                ("https://a.example/x".to_owned(), Look::Target),
                ("https://a.example/x".to_owned(), Look::Link),
                (").".to_owned(), Look::Plain),
            ]
        );
    }

    #[test]
    fn targets_lists_addresses_and_files_once() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("guide.pdf"), b"pdf").unwrap();
        let text = "Built `guide.pdf`, see https://example.com/a. Again: guide.pdf and missing.pdf";
        let full = folder
            .path()
            .join("guide.pdf")
            .to_string_lossy()
            .into_owned();
        assert_eq!(
            targets(text, folder.path()),
            [full, "https://example.com/a".to_owned()]
        );
    }

    #[test]
    fn existing_paths_open_as_files_and_others_stay_text() {
        let folder = std::env::temp_dir().join(format!("wick-links-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::write(folder.join("src/main.rs"), "").unwrap();
        let found = links("src/main.rs:12", Look::Code, &folder);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].1, Look::Target);
        assert!(found[0].0.starts_with("file://") && found[0].0.ends_with("src/main.rs"));
        assert_eq!(found[1], ("src/main.rs:12".to_owned(), Look::Code));
        assert_eq!(links("src/gone.rs", Look::Plain, &folder).len(), 1);
        assert_eq!(links("e.g. version 1.5", Look::Plain, &folder).len(), 1);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
