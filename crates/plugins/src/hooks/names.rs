//! wick tools under the names and input fields Claude Code hooks expect, and back.
//!
//! | wick | hooks see | renamed fields |
//! |---|---|---|
//! | `read` | `Read` | `path` → `file_path`; `paths` → one hook run per path |
//! | `edit` | `Edit` | `path` → `file_path`, `old` → `old_string`, `new` → `new_string`, `all` → `replace_all` |
//! | `write` | `Write` | `path` → `file_path` |
//! | `bash` | `Bash` | `timeout` seconds → milliseconds |
//! | `grep` | `Grep` | `ignore_case` → `-i` |
//! | `glob` | `Glob` | none |
//! | `web_fetch` | `WebFetch` | `query` → `prompt` |
//! | `web_search` | `WebSearch` | none |
//!
//! Paths reach hooks absolute. Fields without a Claude Code twin, such as `cwd`, pass unchanged.

use std::path::Path;

use serde_json::{Map, Value, json};

const MILLISECONDS: u64 = 1000;

pub fn claude_name(tool: &str) -> &str {
    match tool {
        "read" => "Read",
        "edit" => "Edit",
        "write" => "Write",
        "bash" => "Bash",
        "grep" => "Grep",
        "glob" => "Glob",
        "web_fetch" => "WebFetch",
        "web_search" => "WebSearch",
        other => other,
    }
}

fn renames(tool: &str) -> &'static [(&'static str, &'static str)] {
    match tool {
        "read" | "write" => &[("path", "file_path")],
        "edit" => &[
            ("path", "file_path"),
            ("old", "old_string"),
            ("new", "new_string"),
            ("all", "replace_all"),
        ],
        "grep" => &[("ignore_case", "-i")],
        "web_fetch" => &[("query", "prompt")],
        _ => &[],
    }
}

/// The tool input as hooks see it; a `read` of several paths becomes one input per path.
pub fn claude_inputs(tool: &str, input: &Value, root: &Path) -> Vec<Value> {
    if let (Some(paths), Some(fields)) = (input["paths"].as_array(), input.as_object()) {
        return paths
            .iter()
            .map(|path| {
                let mut single = fields.clone();
                single.remove("paths");
                single.insert("path".into(), path.clone());
                claude_input(tool, &Value::Object(single), root)
            })
            .collect();
    }
    vec![claude_input(tool, input, root)]
}

fn claude_input(tool: &str, input: &Value, root: &Path) -> Value {
    let Some(fields) = input.as_object() else {
        return input.clone();
    };
    let mut renamed = rename(fields, renames(tool), false);
    if let Some(Value::String(path)) = renamed.get("file_path") {
        let absolute = root.join(path).display().to_string();
        renamed.insert("file_path".into(), json!(absolute));
    }
    if tool == "bash"
        && let Some(seconds) = fields.get("timeout").and_then(Value::as_u64)
    {
        renamed.insert("timeout".into(), json!(seconds * MILLISECONDS));
    }
    Value::Object(renamed)
}

/// A hook's `updatedInput` turned back into wick's fields.
pub fn wick_input(tool: &str, input: &Value) -> Value {
    let Some(fields) = input.as_object() else {
        return input.clone();
    };
    let mut renamed = rename(fields, renames(tool), true);
    if tool == "bash"
        && let Some(milliseconds) = fields.get("timeout").and_then(Value::as_u64)
    {
        renamed.insert("timeout".into(), json!(milliseconds.div_ceil(MILLISECONDS)));
    }
    Value::Object(renamed)
}

fn rename(fields: &Map<String, Value>, pairs: &[(&str, &str)], back: bool) -> Map<String, Value> {
    fields
        .iter()
        .map(|(key, value)| {
            let target = pairs.iter().find_map(|(wick, claude)| {
                let (from, to) = if back { (claude, wick) } else { (wick, claude) };
                (from == key).then_some(*to)
            });
            (target.unwrap_or(key).to_owned(), value.clone())
        })
        .collect()
}

/// The tool result in the shape Claude Code hooks read most often.
pub fn tool_response(tool: &str, input: &Value, output: &str) -> Value {
    match tool {
        "bash" => json!({"stdout": output, "stderr": "", "interrupted": false, "isImage": false}),
        "read" | "edit" | "write" => {
            json!({"filePath": input["file_path"], "output": output, "success": true})
        }
        _ => json!({"output": output}),
    }
}
