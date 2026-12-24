//! When a command is not found, the commands on PATH with a similar name, so the model tries
//! `python3` after `python` instead of guessing.

use std::collections::BTreeSet;
use std::ffi::OsStr;

/// Similar names shown; more only make the note longer.
const SHOWN: usize = 4;

/// The note to add after a failed command's output, when the shell said a command was missing.
pub fn note(output: &str) -> Option<String> {
    let name = output.lines().find_map(missing_name)?;
    let path = crate::login_path::command_path()?;
    Some(note_for(&name, &similar_on(&path, &name)))
}

fn note_for(name: &str, similar: &[String]) -> String {
    if similar.is_empty() {
        return format!(
            "\nnote: no command named `{name}` or like it is on PATH; it may not be installed"
        );
    }
    format!(
        "\nnote: `{name}` is not on PATH; similar commands that are: {}",
        similar.join(", ")
    )
}

/// The command a shell's not-found line names: `sh: python: command not found`,
/// `zsh:1: command not found: python`, `sh: 1: python: not found`.
fn missing_name(line: &str) -> Option<String> {
    let line = line.trim();
    if let Some((_, name)) = line.split_once("command not found: ") {
        return valid(name);
    }
    let before = line
        .strip_suffix(": command not found")
        .or_else(|| line.strip_suffix(": not found"))?;
    valid(before.rsplit(": ").next()?)
}

fn valid(name: &str) -> Option<String> {
    let name = name.trim();
    let plain = !name.is_empty()
        && name
            .chars()
            .all(|character| character.is_alphanumeric() || "._+-".contains(character));
    plain.then(|| name.to_owned())
}

fn similar_on(path: &OsStr, name: &str) -> Vec<String> {
    let mut found = BTreeSet::new();
    for folder in std::env::split_paths(path) {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let candidate = entry.file_name().to_string_lossy().into_owned();
            if candidate != name && alike(name, &candidate) {
                found.insert(candidate);
            }
        }
    }
    let mut similar: Vec<String> = found.into_iter().collect();
    similar.sort_by_key(String::len);
    similar.truncate(SHOWN);
    similar
}

/// The same command with another version (`python` and `python3.12`, `pip3` and `pip`), or a
/// name one typo away.
fn alike(name: &str, candidate: &str) -> bool {
    let base = |text: &str| -> String {
        text.trim_end_matches(|character: char| character.is_ascii_digit() || character == '.')
            .to_owned()
    };
    let same_base = !base(name).is_empty() && base(name) == base(candidate);
    same_base || (name.chars().count() > 3 && one_edit_apart(name, candidate))
}

fn one_edit_apart(first: &str, second: &str) -> bool {
    let first: Vec<char> = first.chars().collect();
    let second: Vec<char> = second.chars().collect();
    if first.len().abs_diff(second.len()) > 1 {
        return false;
    }
    let prefix = first
        .iter()
        .zip(&second)
        .take_while(|(left, right)| left == right)
        .count();
    let suffix = first[prefix..]
        .iter()
        .rev()
        .zip(second[prefix..].iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    let swapped = first.len() == second.len()
        && first.len() >= prefix + 2
        && first[prefix] == second[prefix + 1]
        && first[prefix + 1] == second[prefix]
        && first[prefix + 2..] == second[prefix + 2..];
    first.len().max(second.len()) - prefix - suffix <= 1 || swapped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_missing_name_from_each_shell() {
        for line in [
            "sh: python: command not found",
            "zsh:1: command not found: python",
            "sh: 1: python: not found",
            "bash: line 1: python: command not found",
        ] {
            assert_eq!(missing_name(line).as_deref(), Some("python"), "{line}");
        }
        assert_eq!(missing_name("error: test not found in module"), None);
    }

    #[test]
    fn finds_other_versions_and_typos_on_the_path() {
        let folder = tempfile::tempdir().unwrap();
        for name in ["python3", "python3.12", "pip3", "pytest", "node", "grep"] {
            std::fs::write(folder.path().join(name), "").unwrap();
        }
        let path = folder.path().as_os_str();
        assert_eq!(similar_on(path, "python"), ["python3", "python3.12"]);
        assert_eq!(similar_on(path, "pip"), ["pip3"]);
        assert_eq!(similar_on(path, "pyhton3"), ["python3"]);
        assert_eq!(similar_on(path, "gerp"), ["grep"]);
        assert_eq!(similar_on(path, "cargo"), Vec::<String>::new());
        assert!(note_for("cargo", &[]).contains("may not be installed"));
        assert!(note_for("python", &["python3".into()]).ends_with("that are: python3"));
    }
}
