use std::fmt::Write;

use serde_json::Value;

use crate::files::{TextFile, write_atomic};
use crate::{ToolContext, ToolOutput};

mod hint;
mod matching;

use matching::{Located, Replacement, line_of};

const ONE_PAIR: &str = "edit takes one path, old and new; make one call per change";
const NO_CHANGE: &str =
    "old and new are the same, so nothing changed; put the corrected text in new";
const STALE_NOTE: &str = "; the file had changed since you read it, those changes were kept";

const MOST_OF_THE_FILE: &str = "note: old was most of the file, so the old text was sent \
again in full; to change most of a file, write it whole with write";
/// `old` at least this many quarters of the file counts as most of it.
const MOST_QUARTERS: usize = 3;
/// A shorter `old` costs little to send, so a short file is edited without the note.
const LONG_OLD_LINES: usize = 10;

fn most_of_the_file(text: &str, old: &str) -> bool {
    old.lines().count() >= LONG_OLD_LINES && old.len() * 4 >= text.len() * MOST_QUARTERS
}

/// The file after the edit, where it starts and what the model should hear about it.
struct Edited {
    text: String,
    first: Replacement,
    count: usize,
    note: &'static str,
}

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let (Some(path), Some(old), Some(new)) = (
        arguments["path"].as_str(),
        arguments["old"].as_str(),
        arguments["new"].as_str(),
    ) else {
        if arguments["edits"].is_array() {
            return ToolOutput::error(ONE_PAIR);
        }
        return ToolOutput::error("path, old and new are required");
    };
    if old.is_empty() {
        return ToolOutput::error("old is empty; use write to create a file");
    }
    let path = context.resolve(path);
    if !path.exists() {
        return ToolOutput::error(format!(
            "{} does not exist; use write to create it",
            context.show(&path)
        ));
    }
    let stale = context.check_fresh(&path);
    let file = match TextFile::load(&path) {
        Ok(file) => file,
        Err(error) => return ToolOutput::error(format!("{}: {error}", context.show(&path))),
    };
    let old = old.replace("\r\n", "\n");
    let new = new.replace("\r\n", "\n");
    if let Err(error) = &stale
        && !(context.was_read(&path) && file.text.matches(old.as_str()).count() == 1)
    {
        return ToolOutput::error(error);
    }
    let all = arguments["all"].as_bool().unwrap_or(false);
    let edited = match apply(&file.text, &old, &new, all) {
        Ok(edited) => edited,
        Err(error) => return ToolOutput::error(format!("{}: {error}", context.show(&path))),
    };
    if let Err(error) = write_atomic(&path, &file.render(&edited.text)) {
        return ToolOutput::error(format!("{}: {error}", context.show(&path)));
    }
    context.remember_read(&path);
    let stale_note = if stale.is_err() { STALE_NOTE } else { "" };
    let imports = crate::imports::check(&path, &edited.text, &context.root)
        .into_iter()
        .chain(crate::checker::note(&path).map(str::to_owned))
        .chain(most_of_the_file(&file.text, &old).then(|| MOST_OF_THE_FILE.to_owned()))
        .fold(String::new(), |text, note| format!("{text}\n{note}"));
    ToolOutput::ok(format!(
        "edited {}{}{stale_note}\n{}{imports}",
        context.show(&path),
        edited.note,
        diff(&file.text, &edited)
    ))
}

/// `text` after the edit `arguments` describe, matched the way the tool matches; None when
/// the tool would refuse it. For showing the change before it is approved.
pub fn edited_text(text: &str, arguments: &Value) -> Option<String> {
    let old = arguments["old"].as_str()?.replace("\r\n", "\n");
    let new = arguments["new"].as_str()?.replace("\r\n", "\n");
    let all = arguments["all"].as_bool().unwrap_or(false);
    (!old.is_empty())
        .then(|| apply(text, &old, &new, all).ok())
        .flatten()
        .map(|edited| edited.text)
}

fn apply(text: &str, old: &str, new: &str, all: bool) -> Result<Edited, String> {
    if old == new {
        return Err(NO_CHANGE.into());
    }
    let mut tries = vec![(old.to_owned(), new.to_owned(), "")];
    if let Some((old, new)) = matching::without_line_numbers(old, new) {
        tries.push((old, new, " (line numbers copied from read were removed)"));
    }
    if let Some((old, new)) = matching::unescaped(old, new) {
        tries.push((
            old,
            new,
            " (\\n, \\t and escaped quotes in old and new were unescaped)",
        ));
    }
    for (old, new, cleaned) in &tries {
        match matching::locate(text, old, new, all) {
            Located::Found(replacements, matched) => {
                let note = if cleaned.is_empty() { matched } else { cleaned };
                let edited = replace(text, replacements, note);
                if edited.text == text {
                    return Err(NO_CHANGE.into());
                }
                return Ok(edited);
            }
            Located::Ambiguous(lines) => {
                return Err(format!(
                    "old matches {} places (lines {}); add surrounding lines or set all",
                    lines.len(),
                    lines
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            Located::Nothing => {}
        }
    }
    Err(hint::closest(text, old))
}

fn replace(text: &str, mut replacements: Vec<Replacement>, note: &'static str) -> Edited {
    let count = replacements.len();
    let mut output = text.to_owned();
    for replacement in replacements.iter().rev() {
        output.replace_range(replacement.start..replacement.end, &replacement.new);
    }
    let first = replacements.swap_remove(0);
    Edited {
        text: output,
        first,
        count,
        note,
    }
}

/// The changed lines of the first replacement with their numbers in the file.
fn diff(original: &str, edited: &Edited) -> String {
    let first = &edited.first;
    let start = line_of(original, first.start);
    let old_lines: Vec<&str> = original[first.start..first.end].lines().collect();
    let new_lines: Vec<&str> = first.new.lines().collect();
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
    if edited.count > 1 {
        let _ = writeln!(output, "… and {} more places", edited.count - 1);
    }
    output
}

#[cfg(test)]
mod tests;
