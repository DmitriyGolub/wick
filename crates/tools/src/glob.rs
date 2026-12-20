use std::path::Path;
use std::time::SystemTime;

use ignore::WalkBuilder;
use ignore::overrides::{Override, OverrideBuilder};
use serde_json::Value;

use crate::{ToolContext, ToolOutput};

const MAX_FILES: usize = 500;

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let Some(pattern) = arguments["pattern"].as_str() else {
        return ToolOutput::error("pattern is required");
    };
    let base = arguments["path"]
        .as_str()
        .map_or_else(|| context.root.clone(), |path| context.resolve(path));
    let filter = match overrides(&base, pattern) {
        Ok(filter) => filter,
        Err(error) => return ToolOutput::error(error),
    };
    let mut files: Vec<(SystemTime, String)> = WalkBuilder::new(&base)
        .build()
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter(|entry| filter.matched(entry.path(), false).is_whitelist())
        .map(|entry| {
            let modified = entry
                .metadata()
                .ok()
                .and_then(|metadata| metadata.modified().ok());
            (
                modified.unwrap_or(SystemTime::UNIX_EPOCH),
                context.show(entry.path()),
            )
        })
        .collect();
    if files.is_empty() {
        return ToolOutput::ok("no files");
    }
    files.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    let total = files.len();
    let mut output: Vec<String> = files
        .into_iter()
        .take(MAX_FILES)
        .map(|(_, path)| path)
        .collect();
    if total > MAX_FILES {
        output.push(format!("… {total} files, showing the newest {MAX_FILES}"));
    }
    ToolOutput::ok(output.join("\n"))
}

/// Files under `root` that the ignore and hidden rules let through, relative to it, at most
/// `limit` of them; for `@` mentions in the interface.
pub fn project_files(root: &Path, limit: usize) -> Vec<String> {
    WalkBuilder::new(root)
        .build()
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            entry
                .path()
                .strip_prefix(root)
                .ok()
                .map(|path| path.to_string_lossy().replace('\\', "/"))
        })
        .take(limit)
        .collect()
}

pub fn overrides(base: &Path, pattern: &str) -> Result<Override, String> {
    let mut builder = OverrideBuilder::new(base);
    builder
        .add(pattern)
        .map_err(|error| format!("bad glob: {error}"))?;
    builder
        .build()
        .map_err(|error| format!("bad glob: {error}"))
}
