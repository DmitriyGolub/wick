//! Folding: older turns become one plain record without asking the model. The user's words
//! and the model's answers stay as they were, each tool call shrinks to one line, and tool
//! output and thinking go. The session file keeps everything, and the record says where it is,
//! so a detail can be read again. Instant, and nothing the user said is lost to a summary.

use std::fmt::Write as _;

use wick_wire::{ContentBlock, Message, Role};

use super::Agent;
use super::compact::{CONTINUE, Compaction, SUMMARY_HEADER, cut_point, estimate, is_prompt};

/// The first line of the message that replaces folded turns.
pub const FOLD_HEADER: &str = "Earlier conversation, folded by wick:";
/// Each message keeps this many characters from its start and from its end, as opencode's
/// `TRANSCRIPT_CLIP` and pi's tool-result clip (2000).
const CLIP_CHARS: usize = 2000;

impl Agent {
    /// Folds everything older than the newest turns that fit in `keep_tokens`. Returns `None`
    /// when there is nothing older to fold.
    pub fn fold(&mut self, keep_tokens: u64) -> Option<Compaction> {
        self.fold_at(cut_point(&self.history, keep_tokens))
    }

    /// Folds as `fold` does, but never the prompt of the turn in progress or what came after it.
    pub(super) fn fold_older_turns(&mut self, keep_tokens: u64) -> Option<Compaction> {
        let current = (0..self.history.len())
            .rev()
            .find(|index| is_prompt(&self.history[*index]))?;
        self.fold_at(cut_point(&self.history, keep_tokens).min(current))
    }

    fn fold_at(&mut self, cut: usize) -> Option<Compaction> {
        if cut == 0 || cut > self.history.len() {
            return None;
        }
        let before = estimate(&self.history);
        let record = record(
            &self.history[..cut],
            self.session.as_ref().map(|log| &log.path),
        );
        let mut kept = vec![
            Message::user_text(record),
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text {
                    text: CONTINUE.into(),
                }],
            },
        ];
        kept.extend_from_slice(&self.history[cut..]);
        if estimate(&kept) >= before {
            return None;
        }
        if let Some(session) = &mut self.session {
            let _ = session.compaction(&kept, before);
        }
        self.history = kept;
        self.budget.forget();
        self.cache.expect("the conversation was folded");
        Some(Compaction {
            before,
            after: estimate(&self.history),
        })
    }
}

fn record(history: &[Message], session: Option<&std::path::PathBuf>) -> String {
    let mut text = String::from(FOLD_HEADER);
    text.push_str("\nTool output and thinking were removed; read files again to see them now.");
    if let Some(path) = session {
        let _ = write!(
            text,
            " The whole conversation, outputs included, is in {} (JSON lines); grep it for a detail you need.",
            path.display()
        );
    }
    text.push('\n');
    for message in history {
        for block in &message.content {
            let line = match (message.role, block) {
                (Role::User, ContentBlock::Text { text }) if text.starts_with(FOLD_HEADER) => {
                    text.lines().skip(2).collect::<Vec<_>>().join("\n")
                }
                (Role::User, ContentBlock::Text { text }) if text.starts_with(SUMMARY_HEADER) => {
                    format!("\n{text}")
                }
                (Role::Assistant, ContentBlock::Text { text }) if text == CONTINUE => continue,
                (Role::User, ContentBlock::Text { text })
                    if crate::permissions::is_wick_note(text) =>
                {
                    continue;
                }
                (Role::User, ContentBlock::Text { text }) => {
                    format!("\nUser: {}", clip(text))
                }
                (Role::Assistant, ContentBlock::Text { text }) if !text.trim().is_empty() => {
                    format!("\nYou: {}", clip(text.trim()))
                }
                (
                    _,
                    ContentBlock::ToolCall {
                        name, arguments, ..
                    },
                ) => {
                    format!("\n  [{name} {}]", super::summary::summary(name, arguments))
                }
                (_, ContentBlock::ToolResult { is_error: true, .. }) => "  (failed)".into(),
                (_, ContentBlock::Image { .. }) => "\n  [an image]".into(),
                _ => continue,
            };
            text.push_str(&line);
        }
    }
    text
}

fn clip(text: &str) -> String {
    if text.len() <= CLIP_CHARS * 2 {
        return text.to_owned();
    }
    let head = text.floor_char_boundary(CLIP_CHARS);
    let tail = text.ceil_char_boundary(text.len() - CLIP_CHARS);
    format!(
        "{} […{} characters…] {}",
        &text[..head],
        tail - head,
        &text[tail..]
    )
}
