use std::io::{BufRead, IsTerminal, Write};
use std::time::Duration;

use serde_json::Value;
use wick_agent::bus::{AgentEvent, Answer};
use wick_agent::{Host, ToolReply};
use wick_tools::ToolContext;
use wick_wire::{StreamEvent, Usage};

use crate::style::{Color, Painter};

const ANSWER_MARK: &str = "⢿";
const STEM: &str = "│ ";
const DIFF_LINES_SHOWN: usize = 12;

/// Print mode: the answer streams to stdout, tool activity and questions go to stderr.
pub struct PrintHost {
    pub tools: ToolContext,
    quiet: bool,
    out: Painter,
    err: Painter,
    at_line_start: bool,
    in_answer: bool,
    held_newlines: usize,
}

impl PrintHost {
    pub fn new(tools: ToolContext, quiet: bool) -> Self {
        Self {
            tools,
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
        if !self.in_answer {
            let _ = write!(stdout, "{} ", self.out.paint(Color::Leaf, ANSWER_MARK));
            self.in_answer = true;
        }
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

    fn stem_line(&self, text: &str) {
        eprintln!("{}{text}", self.err.paint(Color::Stem, STEM));
    }

    fn tool_line(&self, name: &str, summary: &str) {
        let name = self.err.paint(Color::Moss, &format!("{name:<5}"));
        self.stem_line(&format!("{name} {summary}"));
    }

    fn diff_lines(&self, output: &str) {
        let changed: Vec<&str> = output
            .lines()
            .skip(1)
            .filter(|line| line.contains(" -") || line.contains(" +"))
            .collect();
        for line in changed.iter().take(DIFF_LINES_SHOWN) {
            let added = line
                .trim_start()
                .split_once(' ')
                .is_some_and(|(_, rest)| rest.starts_with('+'));
            let (color, text) = if added {
                (Color::Added, *line)
            } else {
                (Color::Removed, *line)
            };
            self.stem_line(
                &self
                    .err
                    .on(color, &self.err.paint(color, &format!("{text:<72}"))),
            );
        }
        if changed.len() > DIFF_LINES_SHOWN {
            self.stem_line(&self.err.paint(
                Color::Dim,
                &format!("… {} more lines", changed.len() - DIFF_LINES_SHOWN),
            ));
        }
    }

    fn finish(&mut self, usage: Usage, elapsed_ms: u64) {
        self.end_answer();
        let seconds = Duration::from_millis(elapsed_ms).as_secs();
        let text = format!(
            "{} in · {} out · cache {:.0}% · {seconds}s",
            thousands(usage.input + usage.cache_read),
            thousands(usage.output),
            usage.cache_hit_rate() * 100.0
        );
        eprintln!(
            "{} {}",
            self.err.paint(Color::Moss, "⠿"),
            self.err.paint(Color::Dim, &text)
        );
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
                self.stem_line(&self.err.paint(Color::Rose, "⡇ failed"));
            }
            AgentEvent::Notice(text) => {
                self.end_answer();
                eprintln!(
                    "{} {}",
                    self.err.paint(Color::Amber, "⣿"),
                    self.err.paint(Color::Amber, &text)
                );
            }
            AgentEvent::TurnEnd { usage, elapsed_ms } => self.finish(usage, elapsed_ms),
            _ => {}
        }
    }

    fn approve(&mut self, tool: &str, _arguments: &Value, summary: &str) -> Answer {
        self.end_answer();
        if !std::io::stdin().is_terminal() {
            return Answer::No {
                reason: "nobody to approve it in print mode; rerun with --dangerously-skip-permissions or allow it in the config".into(),
            };
        }
        self.tool_line(tool, summary);
        let keys = self
            .err
            .paint(Color::Dim, "y yes · a always · n no, say why");
        eprint!(
            "{} {}   {keys}  ",
            self.err.paint(Color::Amber, "⣿"),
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

    fn run_tool(&mut self, name: &str, arguments: &Value) -> ToolReply {
        let output = wick_tools::run(name, arguments, &self.tools);
        if !self.quiet && name == "edit" && !output.is_error {
            self.diff_lines(&output.text);
        }
        ToolReply {
            text: output.text,
            is_error: output.is_error,
        }
    }
}

fn thousands(count: u64) -> String {
    if count < 1000 {
        return count.to_string();
    }
    format!("{:.1}k", count as f64 / 1000.0)
}
