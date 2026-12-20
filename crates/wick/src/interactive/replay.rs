//! The conversation as it stands, shown again: after `/resume`, `-c` and `-r`.

use wick_agent::summary_in;
use wick_agent::turn::compact::{CONTINUE, SUMMARY_HEADER};
use wick_agent::turn::fold::FOLD_HEADER;
use wick_wire::{ContentBlock, Role, WireError};

use wick_agent::permissions::is_wick_note;

use super::host::Session;
use super::{Block, Interface, screen};
use crate::render;
use crate::style::Color;

impl Interface {
    /// Prompts, answers and the calls between them, without tool output.
    pub(super) fn replay(&mut self) {
        let Some((history, root)) = self
            .session
            .as_ref()
            .map(|session| (session.agent.history.clone(), session.agent.root.clone()))
        else {
            return;
        };
        self.meter.context = self
            .session
            .as_ref()
            .map_or(0, |session| session.agent.context_tokens());
        for message in &history {
            for block in &message.content {
                match (message.role, block) {
                    (Role::User, ContentBlock::Text { text })
                        if text.starts_with(SUMMARY_HEADER) || text.starts_with(FOLD_HEADER) =>
                    {
                        self.show_summary(text);
                    }
                    (Role::Assistant, ContentBlock::Text { text }) if text == CONTINUE => {}
                    (Role::User, ContentBlock::Text { text }) if is_wick_note(text) => {}
                    (Role::User, ContentBlock::Text { text }) => {
                        self.end_answer();
                        self.echo_prompt(text);
                        self.stream.previous = Some(Block::Prompt);
                    }
                    (Role::Assistant, ContentBlock::Text { text }) => {
                        self.answer_text(text);
                        self.answer_text("\n");
                    }
                    (
                        Role::Assistant,
                        ContentBlock::ToolCall {
                            name, arguments, ..
                        },
                    ) => {
                        self.end_answer();
                        self.separate(Block::Work);
                        let line = render::tool_line(
                            self.painter,
                            name,
                            &summary_in(name, arguments, &root),
                        );
                        self.finished.push(line);
                    }
                    _ => {}
                }
            }
        }
        self.end_answer();
        self.stream.previous = None;
        let count = history.len();
        self.finished.push(String::new());
        self.say(&format!("continuing this conversation · {count} messages"));
        self.finished.push(String::new());
    }

    /// A summary left by `/compact`, dim and indented, apart from the conversation.
    fn show_summary(&mut self, text: &str) {
        self.say("summary of the earlier conversation:");
        let width = screen::terminal_width().saturating_sub(4);
        let body = text
            .trim_start_matches(SUMMARY_HEADER)
            .trim_start_matches(FOLD_HEADER)
            .trim();
        for line in body.lines() {
            for piece in self.stream.markdown.line(self.painter, line, width) {
                self.finished.push(format!("    {piece}"));
            }
        }
        for piece in self.stream.markdown.finish(self.painter, width) {
            self.finished.push(format!("    {piece}"));
        }
        self.stream.markdown.reset();
    }

    /// The text of the user's message at `index` in the history, if it is a prompt.
    pub(super) fn prompt_at(&self, index: usize) -> Option<String> {
        let message = self.session.as_ref()?.agent.history.get(index)?;
        message.content.iter().find_map(|block| match block {
            ContentBlock::Text { text } if message.role == Role::User && !is_wick_note(text) => {
                Some(text.clone())
            }
            _ => None,
        })
    }

    pub(super) fn compacted(
        &mut self,
        session: Box<Session>,
        result: Result<wick_agent::Compaction, WireError>,
    ) {
        match result {
            Ok(compaction) => {
                self.meter.context = compaction.after;
                self.say(&format!(
                    "compacted · about {} → {} tokens",
                    render::thousands(compaction.before),
                    render::thousands(compaction.after)
                ));
            }
            Err(WireError::Permanent { message, hint }) => {
                self.say(&format!("not compacted: {message} · {hint}"));
            }
            Err(WireError::Transient { message, .. }) => {
                self.say(&format!("not compacted: {message}"));
            }
        }
        self.finished.push(String::new());
        self.session = Some(session);
        self.turn.started = None;
        self.turn.compacting = false;
    }

    /// The prompt on a shaded band, so each request stands out in the scrollback.
    pub(super) fn echo_prompt(&mut self, prompt: &str) {
        let width = screen::terminal_width().saturating_sub(1);
        let flat = prompt.replace('\n', " ↵ ");
        let band = |text: String| {
            let padding = width.saturating_sub(screen::visible_width(&text));
            self.painter
                .on(Color::Shade, &format!("{text}{}", " ".repeat(padding)))
        };
        let mut lines = vec![band(String::new())];
        for (index, piece) in crate::markdown::wrap_plain(&flat, width.saturating_sub(3))
            .into_iter()
            .enumerate()
        {
            let mark = if index == 0 { "› " } else { "  " };
            lines.push(band(format!("{mark}{piece}")));
        }
        lines.push(band(String::new()));
        self.finished.extend(lines);
    }
}
