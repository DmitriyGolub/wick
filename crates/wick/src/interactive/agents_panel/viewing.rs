//! One agent's own transcript in place of main's activity above the input: its calls with
//! what they gave and its answer, read from its session file, then what it does right now.

use std::path::Path;

use wick_agent::summary_in;
use wick_wire::{ContentBlock, Message, Role};

use super::{Entry, Key, State};
use crate::interactive::Interface;
use crate::interactive::screen::terminal_width;
use crate::render;
use crate::style::{Color, Painter};

/// The start of the brief a subagent gets; its own work begins with it.
const BRIEF_START: &str = "[wick: you are a subagent";
const ANSWER_INDENT: &str = "  ";
const JOB_LINES: usize = 200;

/// The viewed agent's transcript, newest lines last, within `room` rows with the header on
/// top; `None` while main is on view.
pub fn viewed_lines(interface: &Interface, room: usize) -> Option<Vec<String>> {
    let key = interface.agents.viewing.as_ref()?;
    let painter = interface.painter;
    let (name, mut body) = if let Key::Job(id) = key {
        (id.clone(), job_lines(interface, id))
    } else {
        let entry = interface.agents.entry(key)?;
        (entry.name.clone(), entry_lines(interface, entry))
    };
    let header = format!("viewing {name} · esc back to main");
    let keep = room.saturating_sub(1);
    body.drain(..body.len().saturating_sub(keep));
    let mut lines = vec![format!("  {}", painter.paint(Color::Leaf, &header))];
    lines.extend(body);
    Some(lines)
}

fn job_lines(interface: &Interface, id: &str) -> Vec<String> {
    let text = interface
        .services
        .jobs
        .tail(id, JOB_LINES)
        .unwrap_or_else(|error| error);
    text.lines()
        .map(|line| {
            let painted = interface.painter.paint(Color::Dim, &format!("│ {line}"));
            format!("  {painted}")
        })
        .collect()
}

/// The agent's calls and answer so far, from its session file when it has one, then the line
/// it is writing and what it does now.
fn entry_lines(interface: &Interface, entry: &Entry) -> Vec<String> {
    let painter = interface.painter;
    let width = terminal_width().saturating_sub(1);
    let mut lines = entry
        .log
        .as_deref()
        .and_then(|log| log_lines(interface, log, width))
        .unwrap_or_else(|| entry.lines.clone());
    if !entry.partial.is_empty() {
        lines.push(format!("{ANSWER_INDENT}{}", entry.partial));
    }
    if entry.is_running() {
        let (mark, color) = if entry.state == State::Waiting {
            ("!", Color::Amber)
        } else {
            (render::WAITING_MARK, Color::Flame)
        };
        let doing = if entry.doing.is_empty() {
            "Starting"
        } else {
            &entry.doing
        };
        lines.push(format!(
            "{} {}",
            painter.paint(color, mark),
            painter.paint(Color::Dim, doing)
        ));
    }
    lines
}

/// The subagent's own part of its session file as transcript lines; `None` when it cannot be
/// read. The file is read again only when it grew.
fn log_lines(interface: &Interface, log: &Path, width: usize) -> Option<Vec<String>> {
    let size = std::fs::metadata(log).ok()?.len();
    let mut cache = interface.agents.log_cache.borrow_mut();
    let fresh = cache
        .as_ref()
        .is_some_and(|cached| cached.path == log && cached.size == size);
    if !fresh {
        let messages = wick_agent::session::read_messages(log).ok()?;
        let start = messages.iter().rposition(is_brief)?;
        *cache = Some(super::LogCache {
            path: log.to_path_buf(),
            size,
            messages: messages[start..].to_vec(),
        });
    }
    let messages = &cache.as_ref()?.messages;
    Some(transcript(
        interface.painter,
        messages,
        &interface.root,
        width,
    ))
}

fn is_brief(message: &Message) -> bool {
    message.role == Role::User
        && message.content.iter().any(
            |block| matches!(block, ContentBlock::Text { text } if text.starts_with(BRIEF_START)),
        )
}

/// Messages as lines: the task, each call with what it gave, and the answers.
pub(super) fn transcript(
    painter: Painter,
    messages: &[Message],
    root: &Path,
    width: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    for message in messages {
        for block in &message.content {
            match (message.role, block) {
                (Role::User, ContentBlock::Text { text }) if !text.starts_with(BRIEF_START) => {
                    let task = crate::text::one_line(text, width.saturating_sub(4));
                    lines.push(painter.paint(Color::Dim, &format!("› {task}")));
                }
                (Role::Assistant, ContentBlock::Text { text }) => {
                    let room = width.saturating_sub(ANSWER_INDENT.len()).max(1);
                    lines.extend(
                        text.trim()
                            .lines()
                            .flat_map(|line| crate::markdown::wrap_plain(line, room))
                            .map(|piece| format!("{ANSWER_INDENT}{piece}")),
                    );
                }
                (
                    Role::Assistant,
                    ContentBlock::ToolCall {
                        id,
                        name,
                        arguments,
                    },
                ) => {
                    let summary = summary_in(name, arguments, root);
                    let (output, is_error) = result_of(messages, id);
                    lines.extend(render::tool_result_lines(
                        painter, name, &summary, &output, is_error,
                    ));
                }
                _ => {}
            }
        }
    }
    lines
}

/// What the call with `id` gave, empty while it still runs.
fn result_of(messages: &[Message], id: &str) -> (String, bool) {
    messages
        .iter()
        .flat_map(|message| &message.content)
        .find_map(|block| match block {
            ContentBlock::ToolResult {
                call_id,
                content,
                is_error,
            } if call_id == id => {
                let text = content
                    .iter()
                    .filter_map(|part| match part {
                        ContentBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Some((text, *is_error))
            }
            _ => None,
        })
        .unwrap_or_default()
}
