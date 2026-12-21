//! `/copy`, `/export` and `/rename`: the last answer to the clipboard, the conversation to a
//! Markdown file, and a name for the conversation in `/resume`.

use std::path::Path;

use wick_agent::permissions::is_wick_note;
use wick_wire::{ContentBlock, Message, Role};

use super::Interface;

/// `/copy`: the model's last answer, as plain text.
pub fn copy(interface: &mut Interface) {
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let Some(answer) = last_answer(&session.agent.history) else {
        interface.say("no answer to copy yet");
        return;
    };
    let how = super::clipboard::copy_text(&answer);
    let lines = answer.lines().count();
    interface.say(&format!(
        "copied the last answer, {lines} lines, with {how}"
    ));
}

/// `/export [FILE]`: the conversation as Markdown, by default `wick-ID.md` in the project.
pub fn export(interface: &mut Interface, file: Option<&str>) {
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    if session.agent.history.is_empty() {
        interface.say("nothing to export yet");
        return;
    }
    let log = session.agent.session.as_ref().map(|log| log.path.clone());
    let id = log.as_deref().and_then(Path::file_stem).map_or_else(
        || "conversation".to_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    let title = log
        .as_deref()
        .and_then(wick_agent::session::read_name)
        .unwrap_or_else(|| format!("wick conversation {id}"));
    let path = session
        .agent
        .root
        .join(file.map_or_else(|| format!("wick-{id}.md"), str::to_owned));
    let text = markdown(&title, &session.agent.history);
    match std::fs::write(&path, text) {
        Ok(()) => interface.say(&format!("saved the conversation in {}", path.display())),
        Err(error) => interface.say(&format!("cannot write {}: {error}", path.display())),
    }
}

/// `/rename NAME`: the name `/resume` and `wick -r` show for this conversation.
pub fn rename(interface: &mut Interface, name: Option<&str>) {
    let Some(name) = name.map(str::trim).filter(|name| !name.is_empty()) else {
        interface.say("/rename NAME names this conversation in /resume");
        return;
    };
    let Some(log) = interface
        .session
        .as_mut()
        .and_then(|session| session.agent.session.as_mut())
    else {
        interface.say("this conversation has no session file to name");
        return;
    };
    match log.rename(name) {
        Ok(()) => interface.say(&format!("this conversation is now “{name}”")),
        Err(error) => interface.say(&format!("cannot name it: {error}")),
    }
}

pub(super) fn last_answer(history: &[Message]) -> Option<String> {
    history
        .iter()
        .rev()
        .filter(|message| message.role == Role::Assistant)
        .map(|message| texts(message, "\n\n"))
        .find(|text| !text.trim().is_empty())
}

fn texts(message: &Message, separator: &str) -> String {
    message
        .content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } if !is_wick_note(text) => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

/// The prompts and answers in order, with one line for each tool call; tool output and
/// thinking stay out.
fn markdown(title: &str, history: &[Message]) -> String {
    let sections: Vec<String> = history
        .iter()
        .filter_map(|message| {
            let calls: Vec<String> = message
                .content
                .iter()
                .filter_map(|block| match block {
                    ContentBlock::ToolCall {
                        name, arguments, ..
                    } => Some(format!(
                        "- `{name}` {}",
                        wick_agent::summary(name, arguments)
                    )),
                    _ => None,
                })
                .collect();
            let parts: Vec<String> = [texts(message, "\n\n"), calls.join("\n")]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect();
            let who = match message.role {
                Role::User => "You",
                Role::Assistant => "wick",
            };
            (!parts.is_empty()).then(|| format!("## {who}\n\n{}", parts.join("\n\n")))
        })
        .collect();
    format!("# {title}\n\n{}\n", sections.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn assistant(content: Vec<ContentBlock>) -> Message {
        Message {
            role: Role::Assistant,
            content,
        }
    }

    fn text(words: &str) -> ContentBlock {
        ContentBlock::Text { text: words.into() }
    }

    #[test]
    fn exports_prompts_answers_and_tool_calls() {
        let history = [
            Message::user_text("fix the test"),
            assistant(vec![
                text("Reading it."),
                ContentBlock::ToolCall {
                    id: "1".into(),
                    name: "read".into(),
                    arguments: json!({"path": "calc.py"}),
                },
            ]),
            Message {
                role: Role::User,
                content: vec![ContentBlock::ToolResult {
                    call_id: "1".into(),
                    content: vec![text("secret output")],
                    is_error: false,
                }],
            },
            assistant(vec![text("Fixed.")]),
        ];
        let exported = markdown("auth", &history);
        assert!(exported.starts_with("# auth\n\n## You\n\nfix the test\n"));
        assert!(exported.contains("## wick\n\nReading it.\n\n- `read` calc.py\n"));
        assert!(exported.ends_with("## wick\n\nFixed.\n"));
        assert!(!exported.contains("secret output"));
        assert_eq!(last_answer(&history).as_deref(), Some("Fixed."));
        assert_eq!(last_answer(&history[..1]), None);
    }
}
