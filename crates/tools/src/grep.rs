use std::fmt::Write;

use regex::{Regex, RegexBuilder};
use serde_json::Value;

use crate::glob::{names_hidden, overrides, walk};
use crate::{ToolContext, ToolOutput};

const MAX_HITS: usize = 200;
const MAX_LINE: usize = 300;

/// Matching lines grouped under their file, and how many there were in all.
#[derive(Default)]
struct Hits {
    shown: String,
    lines: usize,
    files: usize,
}

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let Some(pattern) = arguments["pattern"].as_str() else {
        return ToolOutput::error("pattern is required");
    };
    let ignore_case = arguments["ignore_case"].as_bool().unwrap_or(false);
    let (regex, note) = match compile(pattern, ignore_case) {
        Ok(regex) => (regex, String::new()),
        Err(error) => match compile(&regex::escape(pattern), ignore_case) {
            Ok(regex) => (regex, format!("{error}; searched for it as plain text\n")),
            Err(_) => return ToolOutput::error(error),
        },
    };
    let base = arguments["path"]
        .as_str()
        .map_or_else(|| context.root.clone(), |path| context.resolve(path));
    let filter = match arguments["glob"]
        .as_str()
        .map(|glob| overrides(&base, glob))
    {
        Some(Ok(filter)) => Some(filter),
        Some(Err(error)) => return ToolOutput::error(error),
        None => None,
    };
    let hidden = arguments["glob"].as_str().is_some_and(names_hidden);
    let mut hits = Hits::default();
    for entry in walk(&base, hidden)
        .filter(|entry| entry.path().is_file())
        .filter(|entry| {
            filter
                .as_ref()
                .is_none_or(|filter| filter.matched(entry.path(), false).is_whitelist())
        })
    {
        if context.cancel.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        if let Ok(text) = std::fs::read_to_string(entry.path()) {
            hits.search(&regex, &text, &context.show(entry.path()));
        }
    }
    if hits.lines == 0 {
        return ToolOutput::ok(format!("{note}no matches"));
    }
    if hits.lines > MAX_HITS {
        let _ = write!(
            hits.shown,
            "… {MAX_HITS} of {} matching lines in {} files shown; narrow the search with path or \
             glob",
            hits.lines, hits.files
        );
    }
    ToolOutput::ok(format!("{note}{}", hits.shown.trim_end()))
}

fn compile(pattern: &str, ignore_case: bool) -> Result<Regex, String> {
    RegexBuilder::new(pattern)
        .case_insensitive(ignore_case)
        .build()
        .map_err(|error| {
            let reason = error.to_string();
            let last = reason.lines().last().unwrap_or_default().trim().to_owned();
            format!("bad pattern ({last})")
        })
}

impl Hits {
    fn search(&mut self, regex: &Regex, text: &str, name: &str) {
        let mut found = false;
        for (index, line) in text.lines().enumerate() {
            if !regex.is_match(line) {
                continue;
            }
            self.lines += 1;
            if !found {
                found = true;
                self.files += 1;
                if self.lines <= MAX_HITS {
                    let _ = writeln!(self.shown, "{name}");
                }
            }
            if self.lines <= MAX_HITS {
                let shown: String = line.chars().take(MAX_LINE).collect();
                let _ = writeln!(self.shown, "{}:{shown}", index + 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn searched(arguments: &Value) -> String {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::write(root.join("a.rs"), "fn call(x) {}\ncall(1)\n").unwrap();
        let many = "call(0)\n".repeat(250);
        std::fs::write(root.join("b.rs"), many).unwrap();
        let context = ToolContext::new(root.to_path_buf(), root.join("spill"));
        run(arguments, &context).text
    }

    #[test]
    fn groups_lines_under_their_file_and_counts_the_rest() {
        let output = searched(&json!({"pattern": "fn call", "glob": "*.rs"}));
        assert_eq!(output, "a.rs\n1:fn call(x) {}");
        let output = searched(&json!({"pattern": "call\\("}));
        assert!(
            output.ends_with(
                "… 200 of 252 matching lines in 2 files shown; narrow the search with path or glob"
            ),
            "{output}"
        );
    }

    #[test]
    fn a_broken_pattern_is_searched_as_plain_text() {
        let output = searched(&json!({"pattern": "call(x"}));
        assert_eq!(
            output,
            "bad pattern (error: unclosed group); searched for it as plain text\na.rs\n1:fn call(x) {}"
        );
    }
}
