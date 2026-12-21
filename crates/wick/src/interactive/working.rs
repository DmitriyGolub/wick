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
    let tokens = tokens(interface);
    let speed = rate(tokens, interface.streaming_so_far())
        .map_or_else(String::new, |rate| format!(" · {rate}"));
    let detail = format!(
        "({} · ↓ {} tokens{speed} · esc to stop)",
        duration(elapsed),
        render::thousands(tokens)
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

/// Faster than this the provider sent the reply in a few large pieces, so the time between
/// them says nothing about the model's speed.
const FASTEST_RATE: f64 = 1000.0;
/// Streaming shorter than this gives no rate worth showing.
const SHORTEST_RATE: Duration = Duration::from_secs(1);

impl Interface {
    /// Notes a piece of the stream: a reply streams from its first piece to its last.
    pub(super) fn streamed(&mut self) {
        let now = std::time::Instant::now();
        self.turn.first_delta.get_or_insert(now);
        self.turn.last_delta = Some(now);
    }

    /// The reply ended: its streaming time joins the turn's.
    pub(super) fn reply_streamed(&mut self) {
        if let (Some(first), Some(last)) = (self.turn.first_delta.take(), self.turn.last_delta) {
            self.turn.streaming += last.duration_since(first);
        }
    }

    /// The turn's streaming time with the reply still arriving counted in.
    pub(super) fn streaming_so_far(&self) -> Duration {
        let current = match (self.turn.first_delta, self.turn.last_delta) {
            (Some(first), Some(last)) => last.duration_since(first),
            _ => Duration::ZERO,
        };
        self.turn.streaming + current
    }
}

/// How fast the model writes: `42 tok/s`, once it has streamed long enough to tell.
pub fn rate(tokens: u64, streaming: Duration) -> Option<String> {
    let per_second = tokens as f64 / streaming.as_secs_f64().max(f64::EPSILON);
    (streaming >= SHORTEST_RATE && per_second <= FASTEST_RATE)
        .then(|| format!("{per_second:.0} tok/s"))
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
    fn a_rate_needs_a_second_of_streaming() {
        assert_eq!(rate(500, Duration::from_millis(500)), None);
        assert_eq!(
            rate(500, Duration::from_secs(10)).as_deref(),
            Some("50 tok/s")
        );
    }

    #[test]
    fn minutes_appear_after_a_minute() {
        assert_eq!(duration(Duration::from_secs(59)), "59s");
        assert_eq!(duration(Duration::from_secs(124)), "2m 04s");
    }
}
