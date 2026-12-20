use std::fmt::Write;

use serde_json::Value;

use crate::files::{TextFile, write_atomic};
use crate::{ToolContext, ToolOutput};

#[derive(Debug, PartialEq, Eq)]
enum Found {
    Exact(Vec<usize>),
    /// Matched line by line ignoring trailing spaces: byte range in the file.
    Loose(usize, usize),
    Nothing,
}

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let (Some(path), Some(old), Some(new)) = (
        arguments["path"].as_str(),
        arguments["old"].as_str(),
        arguments["new"].as_str(),
    ) else {
        return ToolOutput::error("path, old and new are required");
    };
    if old.is_empty() {
        return ToolOutput::error("old is empty; use write to create a file");
    }
    let path = context.resolve(path);
    if let Err(error) = context.check_fresh(&path) {
        return ToolOutput::error(error);
    }
    let file = match TextFile::load(&path) {
        Ok(file) => file,
        Err(error) => return ToolOutput::error(format!("{}: {error}", context.show(&path))),
    };
    let old = old.replace("\r\n", "\n");
    let new = new.replace("\r\n", "\n");
    let all = arguments["all"].as_bool().unwrap_or(false);
    let (text, note) = match apply(&file.text, &old, &new, all) {
        Ok(done) => done,
        Err(error) => return ToolOutput::error(format!("{}: {error}", context.show(&path))),
    };
    if let Err(error) = write_atomic(&path, &file.render(&text)) {
        return ToolOutput::error(format!("{}: {error}", context.show(&path)));
    }
    context.remember_read(&path);
    ToolOutput::ok(format!(
        "edited {}{note}\n{}",
        context.show(&path),
        diff(&file.text, &old, &new)
    ))
}

fn apply(text: &str, old: &str, new: &str, all: bool) -> Result<(String, &'static str), String> {
    match find(text, old) {
        Found::Exact(hits) if hits.len() == 1 || all => Ok((text.replace(old, new), "")),
        Found::Exact(hits) => Err(format!(
            "old matches {} places (lines {}); add surrounding lines or set all",
            hits.len(),
            hits.iter()
                .map(|at| (line_of(text, *at)).to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Found::Loose(start, end) => Ok((
            format!("{}{new}{}", &text[..start], &text[end..]),
            " (matched ignoring trailing spaces)",
        )),
        Found::Nothing => Err(nearest_hint(text, old)),
    }
}

fn find(text: &str, old: &str) -> Found {
    let hits: Vec<usize> = text.match_indices(old).map(|(at, _)| at).collect();
    if !hits.is_empty() {
        return Found::Exact(hits);
    }
    let wanted: Vec<&str> = old.lines().map(str::trim_end).collect();
    let lines: Vec<(usize, &str)> = line_starts(text);
    let windows: Vec<usize> = (0..lines.len().saturating_sub(wanted.len() - 1))
        .filter(|&first| {
            wanted
                .iter()
                .enumerate()
                .all(|(offset, want)| lines[first + offset].1.trim_end() == *want)
        })
        .collect();
    match windows.as_slice() {
        [first] => {
            let start = lines[*first].0;
            let last = &lines[first + wanted.len() - 1];
            let mut end = last.0 + last.1.len();
            if old.ends_with('\n') && text[end..].starts_with('\n') {
                end += 1;
            }
            Found::Loose(start, end)
        }
        _ => Found::Nothing,
    }
}

fn line_starts(text: &str) -> Vec<(usize, &str)> {
    let mut at = 0;
    text.split('\n')
        .map(|line| {
            let start = at;
            at += line.len() + 1;
            (start, line)
        })
        .collect()
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

fn nearest_hint(text: &str, old: &str) -> String {
    let first = old
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    match text
        .lines()
        .position(|line| !first.is_empty() && line.contains(first))
    {
        Some(index) => format!(
            "old not found; its first line appears at line {}, read the file again",
            index + 1
        ),
        None => "old not found; read the file again".into(),
    }
}

fn diff(original: &str, old: &str, new: &str) -> String {
    let start = original.find(old).map_or(1, |at| line_of(original, at));
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    let same_start = old_lines
        .iter()
        .zip(&new_lines)
        .take_while(|(left, right)| left == right)
        .count();
    let same_end = old_lines[same_start..]
        .iter()
        .rev()
        .zip(new_lines[same_start..].iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    let mut output = String::new();
    for (offset, text) in old_lines[same_start..old_lines.len() - same_end]
        .iter()
        .enumerate()
    {
        let _ = writeln!(output, "{:>6} -{text}", start + same_start + offset);
    }
    for (offset, text) in new_lines[same_start..new_lines.len() - same_end]
        .iter()
        .enumerate()
    {
        let _ = writeln!(output, "{:>6} +{text}", start + same_start + offset);
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_a_unique_match() {
        assert_eq!(
            apply("a\nb\nc\n", "b\n", "B\n", false).unwrap().0,
            "a\nB\nc\n"
        );
    }

    #[test]
    fn refuses_ambiguous_match_with_line_numbers() {
        let error = apply("x\ny\nx\n", "x", "z", false).unwrap_err();
        assert!(error.contains("2 places (lines 1, 3)"), "{error}");
        assert_eq!(apply("x\ny\nx\n", "x", "z", true).unwrap().0, "z\ny\nz\n");
    }

    #[test]
    fn matches_ignoring_trailing_spaces_and_says_so() {
        let (text, note) = apply(
            "fn a() {  \n  b();\n}\n",
            "fn a() {\n  b();\n",
            "fn a() {\n  c();\n",
            false,
        )
        .unwrap();
        assert_eq!(text, "fn a() {\n  c();\n}\n");
        assert!(note.contains("trailing"));
    }

    #[test]
    fn diff_shows_only_changed_lines_with_their_numbers() {
        let original = "a\nb\nc\nd\n";
        assert_eq!(
            diff(original, "b\nc\nd", "b\nC\nd"),
            "     3 -c\n     3 +C\n"
        );
    }

    #[test]
    fn missing_text_points_to_nearest_line() {
        let error = apply("one\ntwo\n", "two \nthree", "x", false).unwrap_err();
        assert!(error.contains("line 2"), "{error}");
    }
}
