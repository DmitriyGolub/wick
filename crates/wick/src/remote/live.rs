//! One turn as the chat sees it: what the agent does now, the last steps, the meter and the
//! answer so far, rendered as the status message that is edited in place.

use std::fmt::Write;

use std::time::{Duration, Instant};

use super::text::{cut, escape};
use crate::clock::duration;

const SPINNER: [&str; 8] = ["⡀", "⡄", "⡆", "⡇", "⣇", "⣧", "⣷", "⣿"];
/// Steps the status message lists; older ones are counted.
const STEPS_SHOWN: usize = 5;
const ECHO_CHARS: usize = 80;
const STEP_CHARS: usize = 70;
pub const THINKING: &str = "thinking";
pub const WRITING: &str = "writing the answer";
pub const WAITING: &str = "waiting for your approval";

pub struct Step {
    pub line: String,
    pub failed: bool,
}

/// What the turn used: tokens, how full the context is and what it cost.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    pub tokens: u64,
    pub context: String,
    pub cost: Option<String>,
}

pub struct Live {
    pub started: Instant,
    /// The phone's message that started the turn, for its reactions.
    pub prompt_message: Option<i64>,
    /// The prompt typed in the terminal, shown on top of the status.
    pub echo: Option<String>,
    pub phase: String,
    pub steps: Vec<Step>,
    pub usage: Usage,
    pub answer: String,
    pub status_message: Option<i64>,
    /// The message the answer streams into when drafts are refused.
    pub answer_message: Option<i64>,
    pub status_changed: bool,
    pub answer_changed: bool,
    pub frame: usize,
    pub draft: i64,
}

impl Live {
    pub fn new(draft: i64, prompt_message: Option<i64>, echo: Option<String>) -> Self {
        Self {
            started: Instant::now(),
            prompt_message,
            echo,
            phase: THINKING.to_owned(),
            steps: Vec::new(),
            usage: Usage::default(),
            answer: String::new(),
            status_message: None,
            answer_message: None,
            status_changed: true,
            answer_changed: false,
            frame: 0,
            draft,
        }
    }

    pub fn set_phase(&mut self, phase: &str) {
        if self.phase != phase {
            phase.clone_into(&mut self.phase);
            self.status_changed = true;
        }
    }

    pub fn failures(&self) -> usize {
        self.steps.iter().filter(|step| step.failed).count()
    }

    /// The status message: spinner and phase, time and meter, the prompt and the last steps.
    pub fn status_html(&mut self) -> String {
        self.frame += 1;
        let spinner = SPINNER[self.frame % SPINNER.len()];
        let mut head = format!(
            "{spinner} <b>{}</b> · {}",
            escape(&self.phase),
            duration(self.started.elapsed().as_secs())
        );
        if self.usage.tokens > 0 {
            let _ = write!(
                head,
                " · {} tokens",
                crate::render::thousands(self.usage.tokens)
            );
        }
        if !self.usage.context.is_empty() {
            let _ = write!(head, " · context {}", escape(&self.usage.context));
        }
        let mut lines = vec![head];
        if let Some(echo) = &self.echo {
            lines.push(format!("<i>› {}</i>", escape(&cut(echo, ECHO_CHARS))));
        }
        let hidden = self.steps.len().saturating_sub(STEPS_SHOWN);
        if hidden > 0 {
            lines.push(format!("<i>… {hidden} earlier</i>"));
        }
        for step in &self.steps[hidden..] {
            let mark = if step.failed { "✗" } else { "✓" };
            lines.push(format!("{mark} {}", escape(&cut(&step.line, STEP_CHARS))));
        }
        lines.join("\n")
    }

    /// `✓ 6 steps · 1m 12s · $0.03`, or the problem first when the turn failed.
    pub fn summary(&self, problem: Option<&str>) -> String {
        let mut parts = vec![match problem {
            Some(problem) => format!("✗ {problem}"),
            None => format!("✓ {}", steps(self.steps.len())),
        }];
        if problem.is_some() && !self.steps.is_empty() {
            parts.push(steps(self.steps.len()));
        }
        let failures = self.failures();
        if failures > 0 {
            parts.push(format!("{failures} failed"));
        }
        parts.push(duration(self.started.elapsed().as_secs()));
        parts.extend(self.usage.cost.clone());
        escape(&parts.join(" · "))
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

fn steps(count: usize) -> String {
    if count == 1 {
        "1 step".to_owned()
    } else {
        format!("{count} steps")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_shows_the_phase_the_meter_and_the_last_steps() {
        let mut live = Live::new(1, None, Some("fix the failing test".into()));
        for number in 0..7 {
            live.steps.push(Step {
                line: format!("read file{number}.rs"),
                failed: number == 6,
            });
        }
        live.set_phase("running cargo test");
        live.usage = Usage {
            tokens: 12_300,
            context: "41%".into(),
            cost: Some("$0.03".into()),
        };
        let html = live.status_html();
        let lines: Vec<&str> = html.lines().collect();
        assert!(lines[0].ends_with("<b>running cargo test</b> · 0s · 12.3k tokens · context 41%"));
        assert_eq!(lines[1], "<i>› fix the failing test</i>");
        assert_eq!(lines[2], "<i>… 2 earlier</i>");
        assert_eq!(lines[3], "✓ read file2.rs");
        assert_eq!(lines[7], "✗ read file6.rs");
        assert_eq!(live.summary(None), "✓ 7 steps · 1 failed · 0s · $0.03");
        assert_eq!(
            live.summary(Some("stopped")),
            "✗ stopped · 7 steps · 1 failed · 0s · $0.03"
        );
    }
}
