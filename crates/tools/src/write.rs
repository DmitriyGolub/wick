use serde_json::Value;

use crate::files::{TextFile, write_atomic};
use crate::{ToolContext, ToolOutput};

const ELISIONS: &[&str] = &[
    "rest unchanged",
    "rest of the file",
    "existing code",
    "remains the same",
];

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let (Some(path), Some(content)) = (arguments["path"].as_str(), arguments["content"].as_str())
    else {
        return ToolOutput::error("path and content are required");
    };
    let path = context.resolve(path);
    let existing = if path.exists() {
        if let Err(error) = context.check_fresh(&path) {
            return ToolOutput::error(error);
        }
        match TextFile::load(&path) {
            Ok(file) => Some(file),
            Err(error) => return ToolOutput::error(format!("{}: {error}", context.show(&path))),
        }
    } else {
        None
    };
    if let Some(reason) = existing
        .as_ref()
        .and_then(|file| looks_truncated(&file.text, content))
    {
        return ToolOutput::error(format!(
            "refusing to overwrite {}: {reason}; use edit",
            context.show(&path)
        ));
    }
    let rendered = existing
        .as_ref()
        .map_or_else(|| content.to_owned(), |file| file.render(content));
    if let Err(error) = write_atomic(&path, &rendered) {
        return ToolOutput::error(format!("{}: {error}", context.show(&path)));
    }
    context.remember_read(&path);
    let verb = if existing.is_some() {
        "overwrote"
    } else {
        "created"
    };
    let note = crate::imports::check(&path, content, &context.root)
        .into_iter()
        .chain(crate::checker::note(&path).map(str::to_owned))
        .fold(String::new(), |text, note| format!("{text}\n{note}"));
    ToolOutput::ok(format!(
        "{verb} {} ({} lines){note}",
        context.show(&path),
        content.lines().count()
    ))
}

/// Whole-file rewrites from weak models sometimes drop most of the file.
fn looks_truncated(old: &str, new: &str) -> Option<String> {
    let lower = new.to_lowercase();
    if let Some(marker) = ELISIONS
        .iter()
        .find(|marker| lower.contains(*marker) && !old.to_lowercase().contains(*marker))
    {
        return Some(format!(
            "the new content contains a placeholder (\"{marker}\")"
        ));
    }
    let (old_lines, new_lines) = (old.lines().count(), new.lines().count());
    (old_lines >= 20 && new_lines * 2 < old_lines)
        .then(|| format!("it would shrink the file from {old_lines} to {new_lines} lines"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catches_placeholders_and_big_shrinks() {
        assert!(looks_truncated("a\n", "// rest unchanged\n").is_some());
        assert!(looks_truncated(&"x\n".repeat(40), "x\n").is_some());
        assert!(looks_truncated(&"x\n".repeat(10), "x\n").is_none());
    }
}
