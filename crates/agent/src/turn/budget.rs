//! The context budget: how large the conversation may grow in the model's window, and how much
//! of it stays whole when wick frees room.

use wick_wire::{Message, Usage};

/// Newest turns kept word for word when compacting, as Codex (20 000 tokens of user messages)
/// and pi (`keepRecentTokens` 20 000) do; at most a quarter of a small window.
const KEEP_RECENT_TOKENS: u64 = 20_000;
/// Room left free for the next replies and tool outputs: opencode keeps 15% of the window and at
/// least 16 000 tokens (`RESERVE_SHARE`, `RESERVE_MIN`), pi 16 384. One `read` alone can bring
/// 50 KiB, about 12 000 tokens.
const RESERVE_PERCENT: u64 = 15;
const RESERVE_MIN: u64 = 16_000;
/// Clearing old outputs changes the cached prefix, so it happens only when this much comes
/// free, as opencode's `PRUNE_MINIMUM`; at most a tenth of a small window.
const CLEAR_AT_LEAST: u64 = 20_000;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ContextBudget {
    /// The model's context size in tokens, when known.
    pub window: Option<u64>,
    /// `limits.compact_at`: the share of the window at which room is freed.
    pub compact_at: Option<f64>,
    measured: Option<Measured>,
}

/// What the server counted for the last reply, and the message it ended with.
#[derive(Debug, Clone, PartialEq)]
struct Measured {
    length: usize,
    tokens: u64,
    last: Message,
}

impl ContextBudget {
    pub fn new(window: Option<u64>, compact_at: Option<f64>) -> Self {
        Self {
            window,
            compact_at,
            measured: None,
        }
    }

    /// The context size at which wick frees room: `compact_at` of the window when set,
    /// otherwise the window less the reserve. A window smaller than twice the reserve keeps half.
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "a share of the window, clamped to it"
    )]
    pub fn limit(&self) -> Option<u64> {
        let window = self.window.filter(|window| *window > 0)?;
        if let Some(share) = self.compact_at {
            return Some((window as f64 * share.clamp(0.0, 1.0)) as u64);
        }
        let reserve = (window * RESERVE_PERCENT / 100).max(RESERVE_MIN);
        Some(window.saturating_sub(reserve).max(window / 2))
    }

    /// Newest tokens that stay whole when room is freed.
    pub fn keep_tokens(&self) -> u64 {
        self.window.map_or(KEEP_RECENT_TOKENS, |window| {
            (window / 4).min(KEEP_RECENT_TOKENS)
        })
    }

    /// The fewest tokens worth clearing old outputs for.
    pub fn clear_at_least(&self) -> u64 {
        self.window
            .map_or(CLEAR_AT_LEAST, |window| CLEAR_AT_LEAST.min(window / 10))
    }

    /// Remembers what the server counted after a reply, the reply included.
    pub fn measure(&mut self, history: &[Message], usage: Usage) {
        let tokens = usage.input + usage.cache_read + usage.output;
        self.measured = match history.last() {
            Some(last) if tokens > 0 => Some(Measured {
                length: history.len(),
                tokens,
                last: last.clone(),
            }),
            _ => None,
        };
    }

    /// The history changed under the last count: old outputs cleared or turns folded.
    pub fn forget(&mut self) {
        self.measured = None;
    }

    /// The size of the next request: the server's last count and an estimate of what came
    /// after it, or `estimate` of the whole when the history changed under that count.
    pub fn tokens(&self, history: &[Message], estimate: u64) -> u64 {
        match &self.measured {
            Some(measured)
                if measured.length <= history.len()
                    && history.get(measured.length.wrapping_sub(1)) == Some(&measured.last) =>
            {
                measured.tokens + super::compact::estimate(&history[measured.length..])
            }
            _ => estimate,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_leaves_a_reserve_or_follows_compact_at() {
        assert_eq!(ContextBudget::default().limit(), None);
        assert_eq!(
            ContextBudget::new(Some(200_000), None).limit(),
            Some(170_000)
        );
        assert_eq!(ContextBudget::new(Some(20_000), None).limit(), Some(10_000));
        assert_eq!(
            ContextBudget::new(Some(100_000), Some(0.5)).limit(),
            Some(50_000)
        );
        assert_eq!(ContextBudget::new(Some(8_000), None).keep_tokens(), 2_000);
    }

    #[test]
    fn a_count_is_used_only_while_the_history_it_counted_is_there() {
        let mut budget = ContextBudget::default();
        let history = vec![Message::user_text("hi"), Message::user_text("there")];
        let usage = Usage {
            input: 900,
            output: 100,
            ..Usage::default()
        };
        budget.measure(&history, usage);
        assert_eq!(budget.tokens(&history, 5), 1000);
        let mut longer = history.clone();
        longer.push(Message::user_text("x".repeat(400)));
        assert!(budget.tokens(&longer, 5) > 1090);
        assert_eq!(budget.tokens(&history[..1], 5), 5);
        assert_eq!(
            budget.tokens(&[Message::user_text("a"), Message::user_text("b")], 5),
            5
        );
    }
}
