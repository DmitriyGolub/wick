use std::fmt::Write;

use serde_json::Value;

use crate::files::TextFile;
use crate::{ToolContext, ToolOutput};

const LONG_LINE: usize = 2000;
const MAX_FILES: usize = 20;
/// One call with many files returns at most this many files' worth of the single-file limit,
/// so it cannot fill a small model's window at once.
const TOTAL_FILES_WORTH: usize = 2;

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    if let Some(paths) = arguments["paths"].as_array() {
        return read_many(paths, arguments, context);
    }
    let Some(path) = arguments["path"].as_str() else {
        return ToolOutput::error("path or paths is required");
    };
    read_one(path, arguments, context)
}

fn read_many(paths: &[Value], arguments: &Value, context: &ToolContext) -> ToolOutput {
    let paths: Vec<&str> = paths.iter().filter_map(Value::as_str).collect();
    if paths.is_empty() {
        return ToolOutput::error("paths is empty");
    }
    if paths.len() > MAX_FILES {
        return ToolOutput::error(format!("at most {MAX_FILES} files per call"));
    }
    let mut text = String::new();
    let mut failed = 0;
    let budget = context.limits.read_bytes * TOTAL_FILES_WORTH;
    for path in &paths {
        if text.len() >= budget {
            let _ = writeln!(
                text,
                "── {path}\n[not read: this call already returned {} KB; read it in another call]",
                text.len() / 1024
            );
            continue;
        }
        let output = read_one(path, arguments, context);
        failed += usize::from(output.is_error);
        let _ = write!(text, "── {path}\n{}\n", output.text.trim_end());
    }
    ToolOutput {
        text,
        is_error: failed == paths.len(),
        images: Vec::new(),
    }
}

fn read_one(path: &str, arguments: &Value, context: &ToolContext) -> ToolOutput {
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
    fn reads_several_files_in_one_call() {
        let guard = tempfile::tempdir().unwrap();
        let directory = guard.path().to_path_buf();
        std::fs::write(directory.join("a.py"), "first\n").unwrap();
        std::fs::write(directory.join("b.py"), "second\n").unwrap();
        let context = ToolContext::new(directory.clone(), directory.join("spill"));
        let output = run(
            &serde_json::json!({"paths": ["a.py", "b.py", "missing.py"]}),
            &context,
        );
        assert!(!output.is_error);
        assert!(output.text.contains("── a.py\n     1│first"));
        assert!(output.text.contains("── b.py\n     1│second"));
        assert!(output.text.contains("── missing.py\n"));
        assert!(context.check_fresh(&directory.join("b.py")).is_ok());
    }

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
