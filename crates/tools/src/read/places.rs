//! `read` on a folder lists it; `read` on a path that is not there names the files it may mean.

use std::fmt::Write;
use std::path::Path;

use crate::{ToolContext, ToolOutput};

/// Entries a folder listing shows before it says how many more there are.
const MOST_ENTRIES: usize = 500;
const MOST_GUESSES: usize = 3;

pub fn folder(path: &Path, context: &ToolContext) -> ToolOutput {
    let Ok(entries) = std::fs::read_dir(path) else {
        return ToolOutput::error(format!("{}: cannot list this folder", shown(path, context)));
    };
    let mut names: Vec<(bool, String)> = entries
        .flatten()
        .map(|entry| {
            let folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            (!folder, entry.file_name().to_string_lossy().into_owned())
        })
        .collect();
    names.sort();
    let mut output = format!("{} is a folder; its entries:\n", shown(path, context));
    for (file, name) in names.iter().take(MOST_ENTRIES) {
        let _ = writeln!(output, "{name}{}", if *file { "" } else { "/" });
    }
    if names.len() > MOST_ENTRIES {
        let _ = writeln!(output, "… {} entries, use glob to find more", names.len());
    }
    if names.is_empty() {
        output.push_str("(empty)\n");
    }
    ToolOutput::ok(output.trim_end())
}

pub fn missing(path: &Path, context: &ToolContext) -> ToolOutput {
    let mut message = format!("{} does not exist", shown(path, context));
    let Some(parent) = existing_parent(path) else {
        return ToolOutput::error(message);
    };
    let wanted = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().to_lowercase());
    let guesses = guesses(parent, &wanted);
    if parent != path.parent().unwrap_or(parent) {
        let _ = write!(
            message,
            "; the nearest folder that does is {}",
            shown(parent, context)
        );
    } else if !guesses.is_empty() {
        let names: Vec<String> = guesses
            .iter()
            .map(|name| shown(&parent.join(name), context))
            .collect();
        let _ = write!(message, "; did you mean {}?", names.join(", "));
    }
    ToolOutput::error(message)
}

fn existing_parent(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|folder| folder.is_dir())
}

/// Names in `folder` close to `wanted`: the same but for case, sharing the stem, or containing it.
fn guesses(folder: &Path, wanted: &str) -> Vec<String> {
    let stem = wanted.split('.').next().unwrap_or(wanted);
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut ranked: Vec<(usize, String)> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            let rank = if lower == wanted {
                0
            } else if !stem.is_empty() && lower.split('.').next() == Some(stem) {
                1
            } else if stem.len() >= 3 && (lower.contains(stem) || wanted.contains(&lower)) {
                2
            } else if close(&lower, wanted) {
                3
            } else {
                return None;
            };
            Some((rank, name))
        })
        .collect();
    ranked.sort();
    ranked
        .into_iter()
        .take(MOST_GUESSES)
        .map(|(_, name)| name)
        .collect()
}

/// At most two single-character edits apart, for typos such as `hug.log` for `huge.log`.
fn close(left: &str, right: &str) -> bool {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left.len().abs_diff(right.len()) > 2 || left.len() < 3 {
        return false;
    }
    let mut row: Vec<usize> = (0..=right.len()).collect();
    for (index, left_character) in left.iter().enumerate() {
        let mut previous = row[0];
        row[0] = index + 1;
        for (column, right_character) in right.iter().enumerate() {
            let replaced = previous + usize::from(left_character != right_character);
            previous = row[column + 1];
            row[column + 1] = replaced.min(row[column] + 1).min(previous + 1);
        }
    }
    row[right.len()] <= 2
}

fn shown(path: &Path, context: &ToolContext) -> String {
    let text = context.show(path);
    if text.is_empty() { ".".into() } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> (tempfile::TempDir, ToolContext) {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_path_buf();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("huge.log"), "x").unwrap();
        std::fs::write(root.join("README.md"), "x").unwrap();
        (
            directory,
            ToolContext::new(root.clone(), root.join("spill")),
        )
    }

    #[test]
    fn lists_a_folder_with_folders_first() {
        let (directory, context) = setup();
        let output = folder(directory.path(), &context);
        assert_eq!(
            output.text,
            ". is a folder; its entries:\nsrc/\nREADME.md\nhuge.log"
        );
    }

    #[test]
    fn names_the_files_a_wrong_path_may_mean() {
        let (directory, context) = setup();
        let root = directory.path();
        let output = missing(&root.join("hug.log"), &context);
        assert_eq!(
            output.text,
            "hug.log does not exist; did you mean huge.log?"
        );
        let output = missing(&root.join("readme.txt"), &context);
        assert!(
            output.text.ends_with("did you mean README.md?"),
            "{}",
            output.text
        );
        let output = missing(&root.join("lib/deep/a.rs"), &context);
        assert!(
            output.text.ends_with("the nearest folder that does is ."),
            "{}",
            output.text
        );
        let output = missing(&root.join("zzz.txt"), &context);
        assert_eq!(output.text, "zzz.txt does not exist");
    }
}
