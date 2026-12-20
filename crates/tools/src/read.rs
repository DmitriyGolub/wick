use std::fmt::Write;

use serde_json::Value;

use crate::files::TextFile;
use crate::{ToolContext, ToolOutput};

const LONG_LINE: usize = 2000;

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let Some(path) = arguments["path"].as_str() else {
        return ToolOutput::error("path is required");
    };
    let path = context.resolve(path);
    if path.is_dir() {
        return ToolOutput::error(format!("{} is a folder; use glob", context.show(&path)));
    }
    let file = match TextFile::load(&path) {
        Ok(file) => file,
        Err(error) => return ToolOutput::error(format!("{}: {error}", context.show(&path))),
    };
    context.remember_read(&path);
    let offset =
        usize::try_from(arguments["offset"].as_u64().unwrap_or(1).max(1)).unwrap_or(usize::MAX);
    let limit = arguments["limit"]
        .as_u64()
        .map_or(context.limits.read_lines, |limit| {
            usize::try_from(limit).unwrap_or(usize::MAX)
        });
    ToolOutput::ok(numbered(
        &file.text,
        offset,
        limit.min(context.limits.read_lines),
        context.limits.read_bytes,
    ))
}

fn numbered(text: &str, offset: usize, limit: usize, max_bytes: usize) -> String {
    let total = text.lines().count();
    if total == 0 {
        return "(empty file)".into();
    }
    let mut output = String::new();
    let mut last = offset - 1;
    for (index, line) in text.lines().enumerate().skip(offset - 1).take(limit) {
        let shown: String = line.chars().take(LONG_LINE).collect();
        let row = format!("{:>6}│{shown}\n", index + 1);
        if output.len() + row.len() > max_bytes {
            break;
        }
        output.push_str(&row);
        last = index + 1;
    }
    if last < offset {
        return format!("offset {offset} is past the end ({total} lines)");
    }
    if last < total {
        let _ = writeln!(
            output,
            "… lines {offset}-{last} of {total}; continue with offset={}",
            last + 1
        );
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_lines_and_says_how_to_continue() {
        let output = numbered("a\nb\nc\n", 2, 1, 10_000);
        assert_eq!(
            output,
            "     2│b\n… lines 2-2 of 3; continue with offset=3\n"
        );
        assert_eq!(
            numbered("a\n", 5, 10, 10_000),
            "offset 5 is past the end (1 lines)"
        );
    }

    #[test]
    fn stops_at_byte_limit() {
        let text = "x".repeat(50) + "\n" + &"y".repeat(50);
        assert!(numbered(&text, 1, 100, 70).contains("continue with offset=2"));
    }
}
