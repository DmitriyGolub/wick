use std::io::{BufRead, IsTerminal, Write};
use std::sync::Arc;

use serde_json::Value;
use wick_agent::bus::{AgentEvent, Answer};
use wick_agent::{Host, ToolReply, ToolRunner};
use wick_plugins::mcp::{PREFIX, Servers};
use wick_tools::ToolContext;
use wick_wire::{StreamEvent, Usage};

use crate::render::{self, ANSWER_MARK, WAITING_MARK};
use crate::style::{Color, Painter};

/// Exit codes of print mode, as `wick --help` lists them.
pub const EXIT_ERROR: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_CANCELLED: u8 = 130;

/// Hints that name interface commands, and what print mode says instead.
const PRINT_HINTS: [(&str, &str); 5] = [
    (
        "/compact frees room, /new starts over",
        "start over without -c or -r, or pick a model with a larger context with -m",
    ),
    ("with /model", "with -m provider/model"),
    ("/model picks another provider", "-m picks another provider"),
    (
        "/model lists the ones it can use",
        "pick another with -m provider/model",
    ),
    ("/model lists the models", "-m provider/model picks another"),
];

/// A failure that ends print mode without an answer: one JSON object with `error` under
/// `--json`, one line on stderr otherwise.
pub fn fail(json: bool, code: u8, message: &str) -> std::process::ExitCode {
    if json {
        println!(
            "{}",
            serde_json::json!({"answer": "", "error": message, "exit": code})
        );
    } else {
        eprintln!("wick: {message}");
    }
    std::process::ExitCode::from(code)
}

/// A hint written for the interface, with its commands replaced by command line flags.
pub fn print_hint(hint: &str) -> String {
    PRINT_HINTS
        .iter()
        .fold(hint.to_owned(), |text, (command, flag)| {
            text.replace(command, flag)
        })
}

/// Print mode: the answer streams to stdout, tool activity and questions go to stderr.
pub struct PrintHost {
    pub tools: Arc<ToolContext>,
    servers: Servers,
    quiet: bool,
    out: Painter,
    err: Painter,
    at_line_start: bool,
    in_answer: bool,
    held_newlines: usize,
}

impl PrintHost {
    pub fn new(tools: ToolContext, servers: Servers, quiet: bool) -> Self {
        Self {
            tools: Arc::new(tools),
            servers,
            quiet,
            out: Painter::for_stdout(),
            err: Painter::for_stderr(),
            at_line_start: true,
            in_answer: false,
            held_newlines: 0,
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
            let _ = stdout.write_all("\n".repeat(self.held_newlines).as_bytes());
            let _ = stdout.write_all(body.as_bytes());
            self.held_newlines = 0;
            self.at_line_start = false;
        }
        self.held_newlines += trailing;
        let _ = stdout.flush();
    }

    fn end_answer(&mut self) {
        self.held_newlines = 0;
        if !self.at_line_start {
            println!();
            self.at_line_start = true;
        }
        self.in_answer = false;
    }

    fn tool_line(&self, name: &str, summary: &str) {
        eprintln!("{}", render::tool_line(self.err, name, summary));
    }

    fn finish(&mut self, usage: Usage, elapsed_ms: u64) {
        self.end_answer();
        eprintln!("{}", render::finish_line(self.err, usage, elapsed_ms));
    }
}

impl Host for PrintHost {
    fn event(&mut self, event: AgentEvent) {
        if self.quiet {
            return;
        }
        match event {
            AgentEvent::Stream(StreamEvent::TextDelta(text)) => self.answer_text(&text),
            AgentEvent::ToolStart { name, summary, .. } => {
                self.end_answer();
                self.tool_line(&name, &summary);
            }
            AgentEvent::ToolEnd { is_error: true, .. } => {
                eprintln!("{}", render::failed_line(self.err));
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
        let keys = self
            .err
            .paint(Color::Dim, "y yes · a always · n no, say why");
        eprint!(
            "{} {}   {keys}  ",
            self.err.paint(Color::Amber, WAITING_MARK),
            self.err.paint(Color::Amber, "run this?")
        );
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

    fn reader(&self) -> Option<Arc<dyn ToolRunner>> {
        Some(crate::reader::Reader::shared(&self.tools, &self.servers))
    }

    fn run_tool(&mut self, name: &str, arguments: &Value) -> ToolReply {
        if name.starts_with(PREFIX) {
            return self.servers.call(name, arguments, &self.tools);
        }
        let output = wick_tools::run(name, arguments, &self.tools);
        if !self.quiet && name == "edit" && !output.is_error {
            for line in render::diff_lines(self.err, &output.text) {
                eprintln!("{line}");
            }
        }
        ToolReply {
            text: output.text,
            is_error: output.is_error,
            images: output.images,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_in_print_mode_name_flags_not_commands() {
        for hint in [
            "start the model server, or pick another model with /model",
            "top up the account, or /model picks another provider",
            "the key may not cover this model; /model lists the ones it can use",
            "/model lists the models; for a custom provider check base_url",
            "/compact frees room, /new starts over",
        ] {
            let printed = print_hint(hint);
            assert!(
                !printed.contains("/compact") && !printed.contains("/new"),
                "{printed}"
            );
            assert!(
                !printed.contains(" /model") && !printed.starts_with("/model"),
                "{printed}"
            );
        }
    }
}
