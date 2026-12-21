//! The host for print mode: the answer on stdout, tool activity and questions on stderr.

use std::io::{BufRead, IsTerminal, Write};
use std::sync::Arc;

use serde_json::Value;
use wick_agent::bus::{AgentEvent, Answer};
use wick_agent::{Host, ToolReply, ToolRunner};
use wick_plugins::mcp::Servers;
use wick_tools::ToolContext;
use wick_wire::{StreamEvent, Usage};

use crate::render::{self, ANSWER_MARK};
use crate::style::{Color, Painter};

/// Print mode: the answer streams to stdout, tool activity and questions go to stderr.
pub struct PrintHost {
    pub tools: Arc<ToolContext>,
    servers: Servers,
    /// `--json`: stdout holds only the final JSON, so the answer text is not streamed there;
    /// tool activity still goes to stderr, so whoever runs wick sees what it does.
    json: bool,
    out: Painter,
    err: Painter,
    at_line_start: bool,
    in_answer: bool,
    /// Why the last tool call failed, for the `failed` line.
    last_error: Option<String>,
    held_newlines: usize,
    /// `[limits] turn_requests`, when it is set.
    pub limit: Option<super::limit::RequestLimit>,
}

impl PrintHost {
    pub fn new(tools: ToolContext, servers: Servers, json: bool) -> Self {
        Self {
            tools: Arc::new(tools),
            servers,
            json,
            out: Painter::for_stdout(),
            err: Painter::for_stderr(),
            at_line_start: true,
            in_answer: false,
            last_error: None,
            held_newlines: 0,
            limit: None,
        }
    }

    fn answer_text(&mut self, text: &str) {
        let text = if self.in_answer {
            text
        } else {
            text.trim_start_matches('\n')
        };
        if text.is_empty() {
            return;
        }
        let body = text.trim_end_matches('\n');
        let trailing = text.len() - body.len();
        let mut stdout = std::io::stdout().lock();
        if !self.in_answer && stdout.is_terminal() {
            let _ = write!(stdout, "{} ", self.out.paint(Color::Leaf, ANSWER_MARK));
        }
        self.in_answer = true;
        if !body.is_empty() {
            let result = stdout
                .write_all("\n".repeat(self.held_newlines).as_bytes())
                .and_then(|()| stdout.write_all(body.as_bytes()));
            super::leave_if_unread(&result);
            self.held_newlines = 0;
            self.at_line_start = false;
        }
        self.held_newlines += trailing;
        super::leave_if_unread(&stdout.flush());
    }

    fn end_answer(&mut self) {
        self.held_newlines = 0;
        if !self.at_line_start {
            super::out_line("");
            self.at_line_start = true;
        }
        self.in_answer = false;
    }

    fn tool_line(&self, name: &str, summary: &str) {
        eprintln!("{}", render::tool_line(self.err, name, summary));
    }

    fn finish(&mut self, usage: Usage, elapsed_ms: u64) {
        self.end_answer();
        if usage != Usage::default() {
            eprintln!("{}", render::finish_line(self.err, usage, elapsed_ms));
        }
    }
}

impl Host for PrintHost {
    fn event(&mut self, event: AgentEvent) {
        if let (AgentEvent::Stream(StreamEvent::Usage(_)), Some(limit)) = (&event, &mut self.limit)
        {
            limit.answered();
        }
        match event {
            AgentEvent::Stream(StreamEvent::TextDelta(text)) if !self.json => {
                self.answer_text(&text);
            }
            AgentEvent::ToolStart { name, summary, .. } => {
                self.end_answer();
                self.tool_line(&name, &summary);
            }
            AgentEvent::ToolEnd { is_error: true, .. } => {
                let reason = self.last_error.take();
                eprintln!("{}", render::failed_line(self.err, reason.as_deref()));
            }
            AgentEvent::Notice(text) => {
                self.end_answer();
                eprintln!("{}", render::notice_line(self.err, &text));
            }
            AgentEvent::CacheMiss(text) => {
                self.end_answer();
                eprintln!("{}", render::cache_line(self.err, &text));
            }
            AgentEvent::TurnEnd { usage, elapsed_ms } => self.finish(usage, elapsed_ms),
            _ => {}
        }
    }

    fn approve(&mut self, tool: &str, arguments: &Value, summary: &str) -> Answer {
        self.end_answer();
        if !std::io::stdin().is_terminal() {
            return Answer::No {
                reason: format!(
                    "nobody to approve it in print mode; rerun with --no-ask or allow it in {}",
                    crate::paths::shown_config_file()
                ),
            };
        }
        let summary = render::with_media_note(tool, arguments, summary, &self.tools);
        self.tool_line(tool, &summary);
        let question =
            render::question_line(self.err, "run this?", "y yes · a always · n no, say why");
        eprint!("{question}  ");
        let mut line = String::new();
        let _ = std::io::stdin().lock().read_line(&mut line);
        match line.trim() {
            "y" | "yes" => Answer::Yes,
            "a" | "always" => Answer::Always,
            other => Answer::No {
                reason: other.trim_start_matches(['n', ' ']).to_owned(),
            },
        }
    }

    fn show_result(&mut self, name: &str, _summary: &str, reply: &ToolReply) {
        self.last_error = reply
            .is_error
            .then(|| render::failure_reason(name, &reply.text))
            .flatten();
    }

    fn reader(&self) -> Option<Arc<dyn ToolRunner>> {
        Some(crate::reader::Reader::shared(&self.tools, &self.servers))
    }

    fn describe_call(&mut self, name: &str, arguments: &Value) -> Option<Value> {
        crate::browser::describe(name, arguments, &self.tools)
    }

    fn run_tool(&mut self, name: &str, arguments: &Value) -> ToolReply {
        let reply = crate::reader::run_tool(name, arguments, &self.tools, &self.servers);
        self.last_error = reply
            .is_error
            .then(|| render::failure_reason(name, &reply.text))
            .flatten();
        if name == "edit" && !reply.is_error {
            for line in render::diff_lines(self.err, &reply.text) {
                eprintln!("{line}");
            }
        }
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_mode_keeps_the_answer_off_stdout_but_still_reports_tools() {
        let folder = tempfile::tempdir().unwrap();
        let tools = ToolContext::new(folder.path().to_path_buf(), folder.path().join("spill"));
        let servers = Servers::start_with(Vec::new(), folder.path().join("blobs"));
        let mut host = PrintHost::new(tools, servers, true);
        host.event(AgentEvent::Stream(StreamEvent::TextDelta("hello".into())));
        assert!(!host.in_answer);
        assert!(host.at_line_start);
        let mut plain = PrintHost::new(
            ToolContext::new(folder.path().to_path_buf(), folder.path().join("spill")),
            Servers::start_with(Vec::new(), folder.path().join("blobs")),
            false,
        );
        plain.event(AgentEvent::Stream(StreamEvent::TextDelta("hello".into())));
        assert!(plain.in_answer);
    }
}
