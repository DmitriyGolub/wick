//! What a question shows before a call runs: the diff of an edit or a write, the whole command,
//! the page, the prompt of a picture; and the diff an applied edit made, for the transcript.

use serde_json::Value;
use wick_tools::ToolContext;

use crate::diff::{self, Row};
use crate::highlight::{self, Language};
use crate::style::Painter;

/// Diff lines the transcript keeps after an edit.
const TRANSCRIPT_LINES: usize = 8;

/// The question for one call and what it would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub question: &'static str,
    /// What kind of call asks, for the title of the dialog: "Bash command", "Edit file".
    pub title: String,
    /// Why the call is made, when the model said so in the call.
    pub reason: Option<String>,
    pub body: Body,
    /// A run outside the sandbox: asked every time, since "always" would never apply.
    pub unsandboxed: bool,
    /// The rule "always" would add, `bash(npm run *)`; `None` when no rule can spare the question.
    pub always: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Nothing,
    /// The rows, and the language of the file for colors.
    Diff(Vec<Row>, Option<&'static Language>),
    /// Shown whole when the call's line cuts it or it has several lines.
    Whole(String),
    /// Always shown, dim.
    Note(String),
}

pub fn of(tool: &str, arguments: &Value, tools: &ToolContext) -> Preview {
    let text = |key: &str| arguments[key].as_str().unwrap_or_default().to_owned();
    let (question, body) = match tool {
        "edit" => ("apply this edit?", change(tool, arguments, tools)),
        "write" => ("write this file?", change(tool, arguments, tools)),
        "bash" if arguments["unsandboxed"].as_bool() == Some(true) => (
            "run this command without the sandbox?",
            Some(Body::Whole(text("command"))),
        ),
        "bash" => ("run this command?", Some(Body::Whole(text("command")))),
        "web_fetch" => ("fetch this page?", Some(Body::Whole(text("url")))),
        wick_tools::browser::NAME => (
            "let the browser do this?",
            crate::browser::approval_note(arguments).map(Body::Note),
        ),
        wick_tools::IMAGE_TOOL => ("make this image?", Some(Body::Note(text("prompt")))),
        wick_tools::VIDEO_TOOL => ("make this video?", Some(Body::Note(text("prompt")))),
        _ => ("run this?", None),
    };
    Preview {
        question,
        title: title(tool, arguments, tools),
        reason: arguments["description"]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned),
        body: body.unwrap_or(Body::Nothing),
        unsandboxed: tool == "bash" && arguments["unsandboxed"].as_bool() == Some(true),
        always: wick_agent::permissions::always_rule(tool, arguments, &tools.root),
    }
}

fn title(tool: &str, arguments: &Value, tools: &ToolContext) -> String {
    let title = match tool {
        "bash" if arguments["unsandboxed"].as_bool() == Some(true) => {
            "Bash command without the sandbox"
        }
        "bash" => "Bash command",
        "edit" => "Edit file",
        "write" => {
            let path = arguments["path"].as_str().unwrap_or_default();
            if tools.resolve(path).exists() {
                "Overwrite file"
            } else {
                "Create file"
            }
        }
        "web_fetch" => "Fetch",
        "web_search" => "Web search",
        wick_tools::browser::NAME => "Browser",
        wick_tools::IMAGE_TOOL => "Generate image",
        wick_tools::VIDEO_TOOL => "Generate video",
        other => return format!("Tool {other}"),
    };
    title.to_owned()
}

/// The diff an `edit` or a `write` would make to the file as it is now.
pub fn change(tool: &str, arguments: &Value, tools: &ToolContext) -> Option<Body> {
    let name = arguments["path"].as_str()?;
    let language = highlight::language_of_path(name);
    let path = tools.resolve(name);
    let current = std::fs::read_to_string(path)
        .ok()
        .map(|text| text.replace("\r\n", "\n"));
    let rows = if tool == "write" {
        let content = arguments["content"].as_str()?;
        match current {
            Some(current) => diff::between(&current, content, diff::CONTEXT),
            None => diff::created(content),
        }
    } else {
        let old = arguments["old"].as_str()?.replace("\r\n", "\n");
        let new = arguments["new"].as_str()?.replace("\r\n", "\n");
        match current.filter(|current| !old.is_empty() && current.contains(&old)) {
            Some(current) if arguments["all"].as_bool() == Some(true) => {
                diff::between(&current, &current.replace(&old, &new), diff::CONTEXT)
            }
            Some(current) => {
                diff::between(&current, &current.replacen(&old, &new, 1), diff::CONTEXT)
            }
            None => diff::between(&old, &new, diff::CONTEXT),
        }
    };
    Some(Body::Diff(rows, language))
}

/// The diff an applied edit leaves in the transcript.
pub fn transcript_lines(painter: Painter, body: &Body) -> Vec<String> {
    match body {
        Body::Diff(rows, language) => diff::render(painter, rows, TRANSCRIPT_LINES, *language),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_edit_shows_its_diff_in_the_file_with_context() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.rs"), "one\ntwo\nthree\n").unwrap();
        let tools = ToolContext::new(folder.path().to_path_buf(), folder.path().join("spill"));
        let arguments = json!({"path": "a.rs", "old": "two", "new": "TWO"});
        let preview = of("edit", &arguments, &tools);
        assert_eq!(preview.title, "Edit file");
        let lines = transcript_lines(Painter::plain(), &preview.body);
        assert_eq!(
            lines.iter().map(|line| line.trim_end()).collect::<Vec<_>>(),
            ["│    1  one", "│    2 -two", "│    2 +TWO", "│    3  three"]
        );
    }

    #[test]
    fn the_title_names_the_kind_of_call_and_the_reason_comes_along() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("old.txt"), "x").unwrap();
        let tools = ToolContext::new(folder.path().to_path_buf(), folder.path().join("spill"));
        let title = |tool: &str, arguments| of(tool, &arguments, &tools).title;
        assert_eq!(title("write", json!({"path": "new.txt"})), "Create file");
        assert_eq!(title("write", json!({"path": "old.txt"})), "Overwrite file");
        assert_eq!(title("mcp__git__log", json!({})), "Tool mcp__git__log");
        let command = json!({"command": "make", "description": "build it"});
        let preview = of("bash", &command, &tools);
        assert_eq!(preview.title, "Bash command");
        assert_eq!(preview.reason.as_deref(), Some("build it"));
        assert_eq!(preview.body, Body::Whole("make".into()));
    }
}
