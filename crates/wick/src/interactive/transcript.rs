//! What the agent says, turned into lines for the scrollback.

use std::time::Instant;

use wick_agent::TurnEnd;
use wick_agent::bus::AgentEvent;
use wick_wire::StreamEvent;

use super::host::Session;
use super::screen::terminal_width;
use super::{Block, Interface, Thinking};
use crate::render;
use crate::style::{Color, Painter};

const THOUGHT_TAIL_CHARS: usize = 400;
const SUBAGENT: &str = wick_agent::turn::subagent::NAME;
const NESTED_MARK: &str = "↳ ";
const ANSWER_INDENT: usize = 2;
const THOUGHT_INDENT: &str = "    ";

impl Interface {
    pub(super) fn agent_event(&mut self, event: AgentEvent) {
        super::agents_panel::observe(self, &event);
        match event {
            AgentEvent::Stream(StreamEvent::TextDelta(text)) => {
                self.streamed(text.chars().count());
                self.turn.streamed_characters += text.chars().count();
                self.tell_phone(|remote| remote.text(&text));
                self.answer_text(&text);
            }
            AgentEvent::Stream(StreamEvent::ToolCallDelta { arguments, .. }) => {
                self.streamed(arguments.chars().count());
                self.turn.streamed_characters += arguments.chars().count();
            }
            AgentEvent::Stream(StreamEvent::ThinkingDelta(text)) => {
                self.streamed(text.chars().count());
                self.turn.streamed_characters += text.chars().count();
                self.think(&text);
            }
            AgentEvent::Stream(StreamEvent::Usage(usage)) => {
                self.reply_streamed();
                self.meter.usage.add(usage);
                self.meter.reported = true;
                self.meter.spend.add(&usage, self.meter.price);
                self.turn.tokens += usage.output;
                self.turn.streamed_characters = 0;
                self.meter.context = usage.input + usage.cache_read + usage.output;
                self.meter.last_prompt = usage.input + usage.cache_read;
                self.phone_usage();
                self.request_answered(usage.input + usage.cache_read);
            }
            AgentEvent::ToolStart { name, summary, .. } => self.tool_started(name, summary),
            AgentEvent::ToolEnd { .. } => self.turn.running_tool = None,
            AgentEvent::Notice(text) => {
                self.end_answer();
                self.flush_explored();
                let line = render::quiet_notice_line(self.painter, &text);
                self.finished
                    .push(crate::text::fit(&line, terminal_width()));
            }
            AgentEvent::CacheMiss(text) => {
                self.end_answer();
                let line = render::cache_line(self.painter, &text);
                self.finished
                    .push(crate::text::fit(&line, terminal_width()));
            }
            AgentEvent::TurnEnd { usage, elapsed_ms } => self.turn_ended(usage, elapsed_ms),
            _ => {}
        }
    }

    /// The line under a finished turn: tokens, time and the rate when it fits the width.
    fn turn_ended(&mut self, usage: wick_wire::Usage, elapsed_ms: u64) {
        self.end_answer();
        self.flush_explored();
        self.separate(Block::Work);
        if usage == wick_wire::Usage::default() {
            self.stream.previous = None;
            return;
        }
        let mut line = render::finish_line(self.painter, usage, elapsed_ms);
        let width = terminal_width();
        let pieces = self.turn.pieces;
        if let Some(rate) = super::working::rate(usage.output, self.streaming_so_far(), pieces) {
            let rate = self.painter.paint(Color::Dim, &format!(" · {rate}"));
            let visible = crate::text::visible_width;
            if visible(&line) + visible(&rate) < width {
                line.push_str(&rate);
            }
        }
        self.finished.push(crate::text::fit(&line, width));
        self.finished.push(String::new());
        self.stream.previous = None;
    }

    fn tool_started(&mut self, name: String, summary: String) {
        self.end_answer();
        if self.hints.subagent || super::explore::steps(&name, &summary).is_none() {
            self.flush_explored();
        }
        self.tell_phone(|remote| remote.tool_started(&name, &summary));
        self.separate(Block::Work);
        if let Ok(mut progress) = self.services.progress.lock() {
            progress.clear();
        }
        if name == SUBAGENT && !self.hints.subagent {
            self.hints.subagent = true;
            self.separate_step();
            let line = render::tool_line(self.painter, &name, &summary);
            self.finished.push(line);
            return;
        }
        self.turn.running_tool = Some((name, summary));
        self.turn.tool_started = Some(Instant::now());
    }

    fn think(&mut self, text: &str) {
        let thinking = self.stream.thinking.get_or_insert_with(|| Thinking {
            started: Instant::now(),
            tail: String::new(),
            text: String::new(),
        });
        thinking.tail.push_str(text);
        if self.stream.full_thinking {
            thinking.text.push_str(text);
        }
        let extra = thinking
            .tail
            .chars()
            .count()
            .saturating_sub(THOUGHT_TAIL_CHARS);
        if extra > 0 {
            thinking.tail = thinking.tail.chars().skip(extra).collect();
        }
    }

    /// Leaves one quiet line in the scrollback where the model thought, and with
    /// `full_thinking` the thought itself under it.
    pub(super) fn end_thinking(&mut self) {
        if let Some(thinking) = self.stream.thinking.take() {
            let seconds = thinking.started.elapsed().as_secs();
            let full = self.stream.full_thinking && !thinking.text.trim().is_empty();
            let exploring = !self.stream.exploring.steps.is_empty();
            if full {
                self.flush_explored();
            }
            if (seconds > 0 && !exploring) || full {
                self.separate(Block::Work);
                self.finished
                    .push(render::thought_line(self.painter, seconds));
            }
            if full {
                let lines = thought_lines(self.painter, &thinking.text, terminal_width());
                self.finished.extend(lines);
            }
        }
    }

    /// Alt+T: thoughts go to the scrollback whole, or as one line, for the rest of the session.
    pub(super) fn toggle_thinking(&mut self) {
        self.stream.full_thinking = !self.stream.full_thinking;
        self.say(if self.stream.full_thinking {
            "thoughts are shown whole · Alt+T for one line"
        } else {
            "thoughts are shown as one line · Alt+T for whole, Ctrl+O for all of them"
        });
    }

    pub(super) fn answer_text(&mut self, text: &str) {
        if text.trim().is_empty() && self.stream.partial.is_empty() && !self.stream.in_answer {
            return;
        }
        self.end_thinking();
        let text = if self.stream.in_answer || !self.stream.partial.is_empty() {
            text
        } else {
            text.trim_start_matches('\n')
        };
        self.stream.partial.push_str(text);
        while let Some(end) = self.stream.partial.find('\n') {
            let line: String = self.stream.partial.drain(..=end).collect();
            self.answer_line(line.trim_end_matches('\n'));
        }
    }

    /// Wraps a line under its mark; blank lines wait until more text shows they are inside.
    fn answer_line(&mut self, line: &str) {
        let width = terminal_width().saturating_sub(ANSWER_INDENT);
        if line.trim().is_empty() {
            let table = self.stream.markdown.finish(self.painter, width);
            self.push_answer(table);
            self.stream.held_blanks += usize::from(self.stream.in_answer);
            return;
        }
        let pieces = self.stream.markdown.line(self.painter, line, width);
        self.push_answer(pieces);
    }

    fn push_answer(&mut self, pieces: Vec<String>) {
        if pieces.is_empty() {
            return;
        }
        for _ in 0..std::mem::take(&mut self.stream.held_blanks) {
            self.finished.push(String::new());
        }
        if !self.stream.in_answer {
            self.flush_explored();
            self.separate(Block::Answer);
        }
        for piece in pieces {
            let piece = self.answer_prefix() + &piece;
            self.finished.push(piece);
        }
    }

    /// A blank line between the answer and the work around it, as in a chat.
    /// A blank line between one call and the next, so each step reads on its own.
    pub(super) fn separate_step(&mut self) {
        self.separate(Block::Work);
        if std::mem::replace(&mut self.stream.step_shown, true) {
            self.finished.push(String::new());
        }
    }

    pub(super) fn separate(&mut self, block: Block) {
        if self
            .stream
            .previous
            .is_some_and(|previous| previous != block && previous != Block::Prompt)
        {
            self.finished.push(String::new());
        }
        if block != Block::Work {
            self.stream.step_shown = false;
        }
        self.stream.previous = Some(block);
    }

    pub(super) fn tool_done(&mut self, result: super::host::ToolResult) {
        let super::host::ToolResult {
            summary,
            name,
            output,
            is_error,
            change,
            by_user,
        } = result;
        let (name, output, change) = (name.as_str(), output.as_str(), change.as_ref());
        let summary = summary.unwrap_or_else(|| {
            self.turn
                .running_tool
                .as_ref()
                .map_or_else(String::new, |(_, summary)| summary.clone())
        });
        self.tell_phone(|remote| remote.tool_done(name, &summary, output, is_error));
        super::spending::media(self, name, output, is_error);
        if name == "bash" {
            self.hints.sandbox_reason = wick_tools::blocked_reason(output);
        }
        if change.is_none() && !by_user && self.explored(name, &summary, is_error) {
            return;
        }
        let width = terminal_width();
        let full_summary = summary.clone();
        let summary = if name == "bash" {
            let ending = render::without_sandbox_hint(output)
                .0
                .rsplit_once('\n')
                .map_or(output, |(_, ending)| ending);
            let room = width.saturating_sub(name.len() + ending.chars().count() + 10);
            crate::text::cut(&summary, room)
        } else {
            summary
        };
        let lines = match change {
            Some(change) => {
                let mut lines = vec![render::tool_line(self.painter, name, &summary)];
                lines.extend(super::preview::transcript_lines(self.painter, change));
                lines
            }
            None => render::tool_result_lines(self.painter, name, &summary, output, is_error),
        };
        let lines = self.mark_cut(lines, name, &full_summary);
        let lines = if name == SUBAGENT && std::mem::take(&mut self.hints.subagent) {
            subagent_ending(self.painter, lines, output, is_error)
        } else if self.hints.subagent {
            nest(self.painter, lines)
        } else {
            self.separate_step();
            lines
        };
        self.finished
            .extend(lines.iter().map(|line| crate::text::fit(line, width)));
    }

    /// A cut output's marker gets the key that shows the rest, and the call is remembered so
    /// the transcript opens at it.
    fn mark_cut(&mut self, lines: Vec<String>, name: &str, summary: &str) -> Vec<String> {
        let mut cut = false;
        let lines = lines
            .into_iter()
            .map(|line| {
                if !cut && line.contains(render::CUT_MARK) && line.contains(" lines") {
                    cut = true;
                    line.replacen(" lines", " lines · ctrl+o", 1)
                } else {
                    line
                }
            })
            .collect();
        if cut && !self.hints.subagent {
            self.hints.last_cut = Some(super::pager::call_title(name, summary));
        }
        lines
    }

    pub(super) fn answer_prefix(&mut self) -> String {
        if self.stream.in_answer {
            "  ".into()
        } else {
            self.stream.in_answer = true;
            format!("{} ", self.painter.paint(Color::Leaf, render::ANSWER_MARK))
        }
    }

    pub(super) fn end_answer(&mut self) {
        self.end_thinking();
        let rest = std::mem::take(&mut self.stream.partial);
        self.answer_line(rest.trim_end());
        self.answer_line("");
        self.stream.held_blanks = 0;
        self.stream.markdown.reset();
        self.stream.in_answer = false;
    }

    /// Why the turn ended without an answer, wrapped under its mark: amber when stopped,
    /// red when it failed.
    fn show_problem(&mut self, problem: &str, stopped: bool) {
        if self.finished.last().is_some_and(String::is_empty) {
            self.finished.pop();
        }
        let (color, mark) = if stopped {
            (Color::Amber, " ")
        } else {
            (Color::Rose, render::FAILED_MARK)
        };
        let room = terminal_width().saturating_sub(3);
        for (index, row) in crate::text::wrapped(problem, room).iter().enumerate() {
            let lead = if index == 0 { mark } else { " " };
            let line = format!(
                "{} {}",
                self.painter.paint(color, lead),
                self.painter.paint(color, row)
            );
            self.finished.push(line);
        }
        self.finished.push(String::new());
    }

    pub(super) fn turn_done(&mut self, session: Box<Session>, end: &TurnEnd) {
        self.end_answer();
        self.flush_explored();
        let problem = match end {
            TurnEnd::Answered { .. } => None,
            TurnEnd::Cancelled if session.agent.history.len() == self.turn.history_before => {
                Some("stopped before an answer; the prompt is back in the input".to_owned())
            }
            TurnEnd::Cancelled => Some("stopped".to_owned()),
            _ => render::turn_failure(end, str::to_owned),
        };
        self.tell_phone(|remote| remote.turn_end(problem.as_deref()));
        if let Some(problem) = problem {
            self.show_problem(&problem, matches!(end, TurnEnd::Cancelled));
        }
        let withdrawn = matches!(end, TurnEnd::Cancelled | TurnEnd::Blocked { .. })
            && session.agent.history.len() == self.turn.history_before;
        let mut session = session;
        if withdrawn {
            session.checkpoints.forget_last();
            if self.editor.is_empty() {
                self.editor.insert(&self.turn.last_prompt);
            }
        }
        session.save_checkpoints();
        if !self.meter.reported {
            let context = session.agent.context_tokens();
            self.meter.context = context;
        }
        self.session = Some(session);
        self.apply_requested_mode();
        self.end_review();
        if self
            .turn
            .started
            .is_some_and(|started| started.elapsed() >= super::terminal::NOTIFY_AFTER)
        {
            super::terminal::notify(&super::settings::done_note(self));
        }
        self.turn.started = None;
        self.approval = None;
        self.hints.subagent = false;
        if matches!(end, TurnEnd::Answered { .. }) {
            self.hints.plan_offer = self.modes.current == "plan";
            super::compaction::warn_when_filling(self);
            super::compaction::relieve_context(self);
        }
    }
}

/// A thought under its line: dim, italic and indented, wrapped to the screen.
fn thought_lines(painter: Painter, text: &str, width: usize) -> Vec<String> {
    let room = width.saturating_sub(THOUGHT_INDENT.len() + 1).max(1);
    text.trim()
        .lines()
        .flat_map(|line| crate::markdown::wrap_plain(line, room))
        .map(|piece| {
            if piece.is_empty() {
                piece
            } else {
                format!("{THOUGHT_INDENT}{}", painter.italic(Color::Dim, &piece))
            }
        })
        .collect()
}

/// A subagent's call under its `agent` line: shifted right, the call itself marked.
pub(super) fn nest(painter: Painter, lines: Vec<String>) -> Vec<String> {
    let stem = render::stem(painter, "");
    lines
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let rest = line.strip_prefix(&stem).unwrap_or(&line);
            let mark = if index == 0 { NESTED_MARK } else { "  " };
            render::stem(
                painter,
                &format!("{}{rest}", painter.paint(Color::Stem, mark)),
            )
        })
        .collect()
}

/// The end of a subagent whose `agent` line is already shown: its answer, or why it failed.
fn subagent_ending(
    painter: Painter,
    lines: Vec<String>,
    output: &str,
    is_error: bool,
) -> Vec<String> {
    if is_error {
        let reason = output.lines().next().unwrap_or("failed");
        let text = format!("╰╴ failed: {reason}");
        return vec![render::stem(painter, &painter.paint(Color::Rose, &text))];
    }
    lines.into_iter().skip(1).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_whole_thought_is_indented_and_wrapped() {
        let lines = super::thought_lines(
            crate::style::Painter::plain(),
            "first idea\n\nsecond one is longer",
            16,
        );
        assert_eq!(
            lines,
            ["    first idea", "", "    second one", "    is longer"]
        );
    }

    #[test]
    fn a_subagent_call_goes_under_its_agent_line() {
        let lines = vec![
            "│ bash  ls · exit 0".to_owned(),
            "│ ╰╴ notes.txt".to_owned(),
        ];
        assert_eq!(
            super::nest(crate::style::Painter::plain(), lines),
            ["│ ↳ bash  ls · exit 0", "│   ╰╴ notes.txt"]
        );
    }
}
