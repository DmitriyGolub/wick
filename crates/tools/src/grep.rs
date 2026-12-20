use ignore::WalkBuilder;
use regex::RegexBuilder;
use serde_json::Value;

use crate::glob::overrides;
use crate::{ToolContext, ToolOutput};

const MAX_HITS: usize = 200;
const MAX_LINE: usize = 300;

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let Some(pattern) = arguments["pattern"].as_str() else {
        return ToolOutput::error("pattern is required");
    };
    let regex = match RegexBuilder::new(pattern)
        .case_insensitive(arguments["ignore_case"].as_bool().unwrap_or(false))
        .build()
    {
        Ok(regex) => regex,
        Err(error) => return ToolOutput::error(format!("bad pattern: {error}")),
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
    let mut hits = Vec::new();
    'files: for entry in WalkBuilder::new(&base)
        .build()
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter(|entry| {
            filter
                .as_ref()
                .is_none_or(|filter| filter.matched(entry.path(), false).is_whitelist())
        })
    {
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        for (index, line) in text
            .lines()
            .enumerate()
            .filter(|(_, line)| regex.is_match(line))
        {
            if hits.len() == MAX_HITS {
                hits.push(format!(
                    "… stopped at {MAX_HITS} matches; narrow the search"
                ));
                break 'files;
            }
            let shown: String = line.chars().take(MAX_LINE).collect();
            hits.push(format!(
                "{}:{}:{shown}",
                context.show(entry.path()),
                index + 1
            ));
        }
    }
    if hits.is_empty() {
        return ToolOutput::ok("no matches");
    }
    ToolOutput::ok(hits.join("\n"))
}
