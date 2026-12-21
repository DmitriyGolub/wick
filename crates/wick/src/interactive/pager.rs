//! Ctrl+O: the whole conversation as plain text in `$PAGER`, `less -R` by default: prompts,
//! thoughts, answers and every tool's full output. Search and scrolling come from the pager.

use std::path::Path;

use wick_agent::permissions::is_wick_note;
use wick_wire::{ContentBlock, Message, Role};

use super::Interface;
use crate::render::{ANSWER_MARK, THOUGHT_MARK};

const DEFAULT_PAGER: &str = "less -R";
/// What `less` shows on its last line, so it is clear how to get back.
const LESS_PROMPT: &str = "-Pswick transcript · ↑↓ space scroll · / search · q back to wick";
const CALL_MARK: &str = "●";

/// The text for the pager and the line each tool call starts on, counted from 1.
pub struct Transcript {
    pub text: String,
    pub calls: Vec<(usize, String)>,
    width: usize,
}

/// How a call is named in the transcript, so a cut output can be found in it again.
pub fn call_title(name: &str, summary: &str) -> String {
    format!("{CALL_MARK} {name}  {summary}")
}

pub fn open(interface: &mut Interface) {
    let (history, log) = conversation(interface);
    if history.is_empty() {
        interface.say("nothing in the transcript yet");
        return;
    }
    let title = log
        .as_deref()
        .and_then(wick_agent::session::read_name)
        .unwrap_or_else(|| "wick conversation".to_owned());
    let width = super::screen::terminal_width().saturating_sub(1).max(20);
    let mut transcript = build(&title, &history, &interface.root, width);
    let partial = interface.stream.partial.trim();
    if interface.session.is_none() && !partial.is_empty() {
        transcript.block(crate::render::ANSWER_MARK, partial);
    }
    let start = interface.hints.last_cut.take().and_then(|cut| {
        transcript
            .calls
            .iter()
            .rev()
            .find(|(_, title)| *title == cut)
            .map(|(line, _)| *line)
    });
    let file = std::env::temp_dir().join(format!("wick-transcript-{}.txt", std::process::id()));
    if let Err(error) = write_private(&file, &transcript.text) {
        interface.say(&format!("cannot write the transcript: {error}"));
        return;
    }
    let pager = std::env::var("PAGER")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_PAGER.to_owned());
    if let Err(error) = super::external::hand_over(interface, &with_start(&pager, start), &file) {
        interface.say(&format!("cannot start {pager}: {error}"));
    }
    let _ = std::fs::remove_file(&file);
}

/// The conversation and its session file: the session's own, or what the running turn has
/// written to its file so far.
fn conversation(interface: &Interface) -> (Vec<Message>, Option<std::path::PathBuf>) {
    if let Some(session) = interface.session.as_ref() {
        let log = session.agent.session.as_ref().map(|log| log.path.clone());
        return (session.agent.history.clone(), log);
    }
    let log = interface.turn.log.clone();
    let history = log
        .as_deref()
        .and_then(|path| wick_agent::session::read_messages(path).ok())
        .unwrap_or_default();
    (history, log)
}

/// The transcript holds tool output and thoughts, so only its owner may read the file.
fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(text.as_bytes())
}

/// `less` opens at the cut call, or at the end; other pagers as they are.
fn with_start(pager: &str, line: Option<usize>) -> String {
    let program = pager.split_whitespace().next().unwrap_or_default();
    if program != "less" && !program.ends_with("/less") {
        return pager.to_owned();
    }
    let prompt = format!("'{LESS_PROMPT}'");
    match line {
        Some(line) => format!("{pager} {prompt} +{line}g"),
        None => format!("{pager} {prompt} +G"),
    }
}

/// The conversation as plain text: each call with its full output under it.
pub fn build(title: &str, history: &[Message], root: &Path, width: usize) -> Transcript {
    let mut transcript = Transcript {
        text: format!("{title}\n"),
        calls: Vec::new(),
        width,
    };
    let mut pending: Vec<(String, String)> = Vec::new();
    for message in history {
        for block in &message.content {
            match (message.role, block) {
                (Role::User, ContentBlock::Text { text }) if is_wick_note(text) => {}
                (Role::User, ContentBlock::Text { text }) => transcript.block("›", text),
                (Role::Assistant, ContentBlock::Text { text }) => {
                    transcript.block(ANSWER_MARK, text);
                }
                (_, ContentBlock::Thinking { text, .. }) => transcript.block(THOUGHT_MARK, text),
                (_, ContentBlock::Image { .. }) => transcript.block("›", "[image]"),
                (
                    _,
                    ContentBlock::ToolCall {
                        id,
                        name,
                        arguments,
                    },
                ) => {
                    let summary = wick_agent::summary_in(name, arguments, root);
                    pending.push((id.clone(), call_title(name, &summary)));
                }
                (
                    _,
                    ContentBlock::ToolResult {
                        call_id, content, ..
                    },
                ) => {
                    let title = pending
                        .iter()
                        .find(|(id, _)| id == call_id)
                        .map_or_else(|| CALL_MARK.to_owned(), |(_, title)| title.clone());
                    transcript.call(&title, &result_text(content));
                }
            }
        }
    }
    transcript
}

impl Transcript {
    fn line_count(&self) -> usize {
        self.text.lines().count()
    }

    fn block(&mut self, mark: &str, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        self.text.push('\n');
        for (index, line) in text.lines().enumerate() {
            let lead = if index == 0 { mark } else { " " };
            self.wrapped(&format!("{lead} "), "  ", line);
        }
    }

    /// One line cut at word ends to the width, its later rows under the first one's text.
    fn wrapped(&mut self, lead: &str, hanging: &str, line: &str) {
        if line.is_empty() {
            self.text.push('\n');
            return;
        }
        let room = self.width.saturating_sub(hanging.chars().count()).max(10);
        for (index, row) in crate::markdown::wrap_plain(line, room).iter().enumerate() {
            let prefix = if index == 0 { lead } else { hanging };
            self.text.push_str(format!("{prefix}{row}").trim_end());
            self.text.push('\n');
        }
    }

    fn call(&mut self, title: &str, output: &str) {
        self.text.push('\n');
        self.calls.push((self.line_count() + 1, title.to_owned()));
        self.text.push_str(title);
        self.text.push('\n');
        for line in output.trim_end().lines() {
            self.wrapped("  │ ", "  │ ", line);
        }
    }
}

fn result_text(content: &[ContentBlock]) -> String {
    content
        .iter()
        .map(|block| match block {
            ContentBlock::Text { text } => text.as_str(),
            ContentBlock::Image { .. } => "[image]",
            _ => "",
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn every_output_is_whole_and_each_call_has_its_line() {
        let output = (1..=30)
            .map(|number| format!("line {number}"))
            .collect::<Vec<_>>()
            .join("\n");
        let history = [
            Message::user_text("list it"),
            Message {
                role: Role::Assistant,
                content: vec![
                    ContentBlock::Thinking {
                        text: "use ls".into(),
                        signature: None,
                    },
                    ContentBlock::ToolCall {
                        id: "c1".into(),
                        name: "bash".into(),
                        arguments: json!({"command": "ls"}),
                    },
                ],
            },
            Message {
                role: Role::User,
                content: vec![ContentBlock::ToolResult {
                    call_id: "c1".into(),
                    content: vec![ContentBlock::Text { text: output }],
                    is_error: false,
                }],
            },
        ];
        let transcript = build("auth", &history, Path::new("/work"), 80);
        let lines: Vec<&str> = transcript.text.lines().collect();
        assert_eq!(&lines[..6], ["auth", "", "› list it", "", "∴ use ls", ""]);
        assert_eq!(transcript.calls, [(7, "● bash  ls".to_owned())]);
        assert_eq!(lines[6], "● bash  ls");
        assert_eq!(lines[36], "  │ line 30");
    }

    #[test]
    fn less_shows_the_prompt_text_on_every_line() {
        assert!(LESS_PROMPT.starts_with("-Ps"));
        assert!(!LESS_PROMPT.contains(['?', ':', '.', '%', '\\']));
    }

    #[test]
    fn only_less_is_told_where_to_start() {
        let prompt = format!("'{LESS_PROMPT}'");
        assert_eq!(
            with_start("less -R", Some(12)),
            format!("less -R {prompt} +12g")
        );
        assert_eq!(
            with_start("/usr/bin/less", None),
            format!("/usr/bin/less {prompt} +G")
        );
        assert_eq!(
            with_start("bat --paging=always", Some(3)),
            "bat --paging=always"
        );
    }
}
