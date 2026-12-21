//! The one line a tool call is shown by: the path, command, pattern or address it works on.

use serde_json::Value;

mod browser;

/// How much of an MCP call's arguments the one-line summary shows.
const SUMMARY_CHARS: usize = 120;

pub fn summary(tool: &str, arguments: &Value) -> String {
    if let Some(paths) = arguments["paths"].as_array() {
        return paths
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
    }
    if tool.starts_with("mcp__") {
        let compact = arguments.to_string();
        return match compact.char_indices().nth(SUMMARY_CHARS) {
            Some((end, _)) => format!("{}…", &compact[..end]),
            None => compact,
        };
    }
    if tool == "bash" {
        let command = one_line(arguments["command"].as_str().unwrap_or_default());
        return if arguments["run_in_background"].as_bool() == Some(true) {
            format!("{command}  (in the background)")
        } else if arguments["unsandboxed"].as_bool() == Some(true) {
            format!("{command}  (without sandbox)")
        } else {
            command
        };
    }
    if tool == "web_fetch" {
        let url = arguments["url"].as_str().unwrap_or_default();
        return match arguments["query"]
            .as_str()
            .filter(|query| !query.is_empty())
        {
            Some(query) => format!("{url}  ({query})"),
            None => url.to_owned(),
        };
    }
    if tool == "web_search" && arguments["read"].as_u64().unwrap_or(0) > 0 {
        return format!(
            "{}  (and read the top {})",
            arguments["query"].as_str().unwrap_or_default(),
            arguments["read"]
        );
    }
    if tool == "plan" {
        return plan_summary(arguments);
    }
    if tool == "browser" {
        return browser::summary(arguments);
    }
    if matches!(tool, "grep" | "glob") {
        return searched(arguments);
    }
    let key = match tool {
        "web_search" => "query",
        "grep" | "glob" => "pattern",
        "agent" => "task",
        "skill" => "name",
        "bash_output" | "bash_kill" => "id",
        _ => "path",
    };
    arguments[key].as_str().unwrap_or_default().to_owned()
}

/// The pattern, and the folder it is looked for in when the call names one: `*.rs in src`.
fn searched(arguments: &Value) -> String {
    let pattern = arguments["pattern"].as_str().unwrap_or_default();
    match arguments["path"].as_str() {
        Some(path) if !path.is_empty() && path != "." => format!("{pattern} in {path}"),
        _ => pattern.to_owned(),
    }
}

/// `2/5 done · run the tests`: how far the plan is and the step that runs now.
fn plan_summary(arguments: &Value) -> String {
    let items = arguments["items"].as_array().map_or(&[][..], Vec::as_slice);
    let status = |item: &&Value| item["status"].as_str().unwrap_or_default().to_owned();
    let done = items.iter().filter(|item| status(item) == "done").count();
    let now = items
        .iter()
        .find(|item| status(item) == "doing")
        .and_then(|item| item["text"].as_str());
    match now {
        Some(text) => format!("{done}/{} done · {}", items.len(), one_line(text)),
        None => format!("{done}/{} done", items.len()),
    }
}

/// The summary with paths inside `root` shown from it, as models often pass absolute ones.
/// A command stays as the model wrote it.
pub fn summary_in(tool: &str, arguments: &Value, root: &std::path::Path) -> String {
    let summary = summary(tool, arguments);
    if tool == "bash" {
        return summary;
    }
    let root = root.display().to_string();
    let inside = summary.replace(&format!("{root}/"), "");
    if inside == root {
        ".".to_owned()
    } else {
        inside
    }
}

/// The first line of a command, and how many lines it has when there are more.
fn one_line(command: &str) -> String {
    let command = command.trim();
    let count = command.lines().count();
    match command.lines().next() {
        Some(first) if count > 1 => format!("{first} … ({count} lines)"),
        _ => command.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_search_names_its_folder() {
        assert_eq!(summary("glob", &json!({"pattern": "*.rs"})), "*.rs");
        assert_eq!(
            summary("grep", &json!({"pattern": "todo", "path": "src"})),
            "todo in src"
        );
        assert_eq!(summary("glob", &json!({"pattern": "*", "path": "."})), "*");
    }

    #[test]
    fn marks_commands_that_leave_the_sandbox() {
        assert_eq!(summary("bash", &json!({"command": "ls"})), "ls");
        assert_eq!(
            summary("bash", &json!({"command": "ls", "unsandboxed": true})),
            "ls  (without sandbox)"
        );
        assert_eq!(
            summary("bash", &json!({"command": "cd x\nmake\nmake test\n"})),
            "cd x … (3 lines)"
        );
    }

    #[test]
    fn a_plan_shows_its_progress_and_the_running_step() {
        let plan = json!({"items": [
            {"text": "read", "status": "done"},
            {"text": "test", "status": "doing"},
        ]});
        assert_eq!(summary("plan", &plan), "1/2 done · test");
        assert_eq!(summary("plan", &json!({})), "0/0 done");
    }

    #[test]
    fn shows_paths_inside_the_project_from_its_root() {
        let root = std::path::Path::new("/work/app");
        let read = json!({"path": "/work/app/src/main.rs"});
        assert_eq!(summary_in("read", &read, root), "src/main.rs");
        let both = json!({"paths": ["/work/app/a.rs", "/etc/hosts"]});
        assert_eq!(summary_in("read", &both, root), "a.rs, /etc/hosts");
        assert_eq!(
            summary_in("glob", &json!({"pattern": "/work/app"}), root),
            "."
        );
        let command = json!({"command": "cat /work/app/a.rs"});
        assert_eq!(summary_in("bash", &command, root), "cat /work/app/a.rs");
    }

    #[test]
    fn shows_the_address_and_the_query_of_web_calls() {
        assert_eq!(
            summary(
                "web_fetch",
                &json!({"url": "https://a.example/x", "query": "cache"})
            ),
            "https://a.example/x  (cache)"
        );
        assert_eq!(summary("web_search", &json!({"query": "rust"})), "rust");
        assert_eq!(
            summary("web_search", &json!({"query": "rust", "read": 3})),
            "rust  (and read the top 3)"
        );
    }
}
