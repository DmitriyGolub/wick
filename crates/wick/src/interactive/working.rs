//! The status while a turn runs: a growing sprout, a word that changes now and then, the time
//! and the tokens so far, ticking each second; under it one line of what runs now, or a tip.

use std::time::Duration;

use super::Interface;
use crate::render;
use crate::style::Color;

const SPROUT: [&str; 13] = [
    "⡀", "⡄", "⡆", "⡇", "⣇", "⣧", "⣷", "⣿", "⣾", "⣶", "⣦", "⣤", "⣀",
];
const SPROUT_CYCLE_MS: u128 = 1600;
const WORDS: [&str; 6] = [
    "Growing",
    "Kindling",
    "Sprouting",
    "Rooting",
    "Unfurling",
    "Flickering",
];
/// How long one word stays before the next.
const WORD_SECONDS: u64 = 8;
const TIPS: [&str; 5] = [
    "Shift+Enter or Ctrl+J starts a new line",
    "↑ brings back what you typed before",
    "n on a question lets you tell the model why not",
    "/new starts a clean conversation, /status shows the session",
    "Esc stops the turn, the conversation stays",
];
const CHARACTERS_PER_TOKEN: u64 = 4;
/// The branch the line under the status hangs from.
pub const BRANCH: &str = "⎿ ";

/// The status line and the line under it: `now` when something runs, else what the turn waits
/// for and a tip.
pub fn working_lines(interface: &Interface, now: Option<String>) -> Option<String> {
    let started = interface.turn.started?;
    let painter = interface.painter;
    let elapsed = started.elapsed();
    let frame = (elapsed.as_millis() % SPROUT_CYCLE_MS) * SPROUT.len() as u128 / SPROUT_CYCLE_MS;
    let sprout = SPROUT[usize::try_from(frame).unwrap_or(0)];
    let turn =
        interface.turn.count + usize::try_from(elapsed.as_secs() / WORD_SECONDS).unwrap_or(0);
    let word = WORDS[turn % WORDS.len()];
    let detail = format!(
        "({} · ↓ {} tokens · esc to stop)",
        duration(elapsed),
        render::thousands(tokens(interface))
    );
    let under = now.unwrap_or_else(|| {
        let tip = TIPS[interface.turn.count % TIPS.len()];
        painter.paint(Color::Dim, &format!("{} · tip: {tip}", doing(interface)))
    });
    Some(format!(
        "{} {} {}\n  {}{under}",
        painter.paint(Color::Flame, sprout),
        painter.paint(Color::Flame, &format!("{word}…")),
        painter.paint(Color::Dim, &detail),
        painter.paint(Color::Stem, BRANCH),
    ))
}

/// Tokens the turn produced: what the server counted, and an estimate of what streamed since.
fn tokens(interface: &Interface) -> u64 {
    let streamed =
        u64::try_from(interface.turn.streamed_characters).unwrap_or(0) / CHARACTERS_PER_TOKEN;
    interface.turn.tokens + streamed
}

fn doing(interface: &Interface) -> &'static str {
    if interface.turn.compacting {
        "summarizing the conversation"
    } else if interface.hints.subagent {
        "the subagent works"
    } else if interface.stream.in_answer || !interface.stream.partial.is_empty() {
        "writing"
    } else {
        "waiting for the model"
    }
}

/// Time as the status shows it: `42s`, `3m 05s`.
pub fn duration(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_appear_after_a_minute() {
        assert_eq!(duration(Duration::from_secs(59)), "59s");
        assert_eq!(duration(Duration::from_secs(124)), "2m 04s");
    }
}
