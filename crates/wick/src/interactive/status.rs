//! The line under the conversation while a turn runs: a growing sprout, a word, time, tokens and
//! what the model is doing, with a tip under it.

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
const TIPS: [&str; 5] = [
    "Shift+Enter or Ctrl+J starts a new line",
    "↑ brings back what you typed before",
    "n on a question lets you tell the model why not",
    "/new starts a clean conversation, /status shows the session",
    "Esc stops the turn, the conversation stays",
];
const CHARACTERS_PER_TOKEN: u64 = 4;
const TIP_BRANCH: &str = "╰╴";

pub fn working_lines(interface: &Interface) -> Option<String> {
    let started = interface.turn.started?;
    let painter = interface.painter;
    let elapsed = started.elapsed();
    let frame = (elapsed.as_millis() % SPROUT_CYCLE_MS) * SPROUT.len() as u128 / SPROUT_CYCLE_MS;
    let sprout = SPROUT[usize::try_from(frame).unwrap_or(0)];
    let word = WORDS[interface.turn.count % WORDS.len()];
    let streamed =
        u64::try_from(interface.turn.streamed_characters).unwrap_or(0) / CHARACTERS_PER_TOKEN;
    let tokens = interface.turn.tokens + streamed;
    let detail = format!(
        "({} · ↓ {} tokens · {})",
        duration(elapsed),
        render::thousands(tokens),
        doing(interface)
    );
    let tip = TIPS[interface.turn.count % TIPS.len()];
    Some(format!(
        "{} {} {}\n  {} {}",
        painter.paint(Color::Flame, sprout),
        painter.paint(Color::Flame, &format!("{word}…")),
        painter.paint(Color::Dim, &detail),
        painter.paint(Color::Stem, TIP_BRANCH),
        painter.paint(Color::Dim, &format!("tip: {tip} · esc to stop"))
    ))
}

fn doing(interface: &Interface) -> String {
    if interface.turn.compacting {
        "summarizing the conversation".into()
    } else if let Some((tool, _)) = &interface.turn.running_tool {
        format!("running {tool}")
    } else if interface.hints.subagent {
        "the subagent works".into()
    } else if interface.stream.thinking.is_some() {
        "thinking".into()
    } else if interface.stream.in_answer || !interface.stream.partial.is_empty() {
        "writing".into()
    } else {
        "waiting for the model".into()
    }
}

fn duration(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {}s", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes_appear_after_a_minute() {
        assert_eq!(duration(Duration::from_secs(59)), "59s");
        assert_eq!(duration(Duration::from_secs(124)), "2m 4s");
    }
}
