//! What a question shows before a call runs: the diff of an edit or a write, the whole command,
//! the page, the prompt of a picture; and the diff an applied edit made, for the transcript.

use serde_json::Value;
use wick_tools::ToolContext;

use crate::diff::{self, Row};
use crate::style::{Color, Painter};

/// Diff lines a question shows at most.
const QUESTION_LINES: usize = 20;
/// Diff lines the transcript keeps after an edit.
const TRANSCRIPT_LINES: usize = 12;
const STEM: &str = "│   ";
/// Rows the input, the rules, the footer and the question with its answers take under a preview.
const ROWS_AROUND: usize = 16;

/// The question for one call and what it would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub question: &'static str,
    pub body: Body,
    /// A run outside the sandbox: asked every time, since "always" would never apply.
    pub unsandboxed: bool,
    /// The rule "always" would add, `bash(npm run *)`; `None` when no rule can spare the question.
    pub always: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Nothing,
    Diff(Vec<Row>),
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
        wick_tools::IMAGE_TOOL => ("make this image?", Some(Body::Note(text("prompt")))),
        wick_tools::VIDEO_TOOL => ("make this video?", Some(Body::Note(text("prompt")))),
        _ => ("run this?", None),
    };
    Preview {
        question,
        body: body.unwrap_or(Body::Nothing),
        unsandboxed: tool == "bash" && arguments["unsandboxed"].as_bool() == Some(true),
        always: wick_agent::permissions::always_rule(tool, arguments, &tools.root),
    }
}

/// The diff an `edit` or a `write` would make to the file as it is now.
pub fn change(tool: &str, arguments: &Value, tools: &ToolContext) -> Option<Body> {
    let path = tools.resolve(arguments["path"].as_str()?);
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
    Some(Body::Diff(rows))
}

/// The lines under the call in a question; `cut` says whether the call's line was cut.
pub fn question_lines(painter: Painter, body: &Body, cut: bool, height: usize) -> Vec<String> {
    match body {
        Body::Diff(rows) => {
            let room = height.saturating_sub(ROWS_AROUND).clamp(3, QUESTION_LINES);
            diff::render(painter, rows, room)
        }
        Body::Whole(text) if cut || text.contains('\n') => indented(painter, text, false),
        Body::Note(text) => indented(painter, text, true),
        Body::Nothing | Body::Whole(_) => Vec::new(),
    }
}

/// Why the sandbox stopped the command that now asks to run without it.
pub fn sandbox_lines(painter: Painter, reason: &str) -> Vec<String> {
    indented(painter, &format!("blocked in the sandbox: {reason}"), true)
}

/// The diff an applied edit leaves in the transcript.
pub fn transcript_lines(painter: Painter, body: &Body) -> Vec<String> {
    match body {
        Body::Diff(rows) => diff::render(painter, rows, TRANSCRIPT_LINES),
        _ => Vec::new(),
    }
}

/// Every line of `text` under the stem, indented and wrapped to the terminal.
fn indented(painter: Painter, text: &str, dim: bool) -> Vec<String> {
    let room = super::screen::terminal_width().saturating_sub(STEM.chars().count() + 1);
    text.lines()
        .flat_map(|line| crate::markdown::wrap_plain(line, room))
        .map(|line| {
            let line = line.replace('\t', "    ").replace('\r', "");
            let line = if dim {
                painter.paint(Color::Dim, &line)
            } else {
                line
            };
            format!("{}{line}", painter.paint(Color::Stem, STEM))
        })
        .collect()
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
        assert_eq!(preview.question, "apply this edit?");
        let lines = question_lines(Painter::plain(), &preview.body, false, 40);
        assert_eq!(
            lines.iter().map(|line| line.trim_end()).collect::<Vec<_>>(),
            ["│    1  one", "│    2 -two", "│    2 +TWO", "│    3  three"]
        );
    }

    #[test]
    fn a_command_is_shown_whole_only_when_its_line_does_not_hold_it() {
        let tools = ToolContext::new(std::env::temp_dir(), std::env::temp_dir());
        let short = of("bash", &json!({"command": "ls"}), &tools);
        assert_eq!(short.question, "run this command?");
        assert_eq!(
            question_lines(Painter::plain(), &short.body, false, 40),
            Vec::<String>::new()
        );
        let long = of("bash", &json!({"command": "cd x\nmake"}), &tools);
        assert_eq!(
            question_lines(Painter::plain(), &long.body, false, 40),
            ["│   cd x", "│   make"]
        );
    }
}
