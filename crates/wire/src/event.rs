use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    /// Prompt tokens not read from the cache, `cache_write` included.
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    /// The part of `input` written to the cache, which some providers bill higher.
    pub cache_write: u64,
    /// What the provider says the reply cost, in millionths of a dollar; 0 when it does not say.
    pub cost_micros: u64,
}

impl Usage {
    pub fn add(&mut self, other: Usage) {
        self.input += other.input;
        self.output += other.output;
        self.cache_read += other.cache_read;
        self.cache_write += other.cache_write;
        self.cost_micros += other.cost_micros;
    }

    /// What was added after `earlier`, for counts that only grow.
    #[must_use]
    pub fn since(self, earlier: Usage) -> Usage {
        Usage {
            input: self.input.saturating_sub(earlier.input),
            output: self.output.saturating_sub(earlier.output),
            cache_read: self.cache_read.saturating_sub(earlier.cache_read),
            cache_write: self.cache_write.saturating_sub(earlier.cache_write),
            cost_micros: self.cost_micros.saturating_sub(earlier.cost_micros),
        }
    }

    /// Share of input tokens served from the prompt cache, 0.0 when nothing was sent.
    pub fn cache_hit_rate(&self) -> f64 {
        let total = self.input + self.cache_read;
        if total == 0 {
            return 0.0;
        }
        self.cache_read as f64 / total as f64
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StopReason {
    #[default]
    EndTurn,
    ToolUse,
    MaxTokens,
    Cancelled,
}

/// How the agent should react to a failed request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    Transient {
        message: String,
        retry_after_ms: Option<u64>,
    },
    Permanent {
        message: String,
        hint: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    TextDelta(String),
    ThinkingDelta(String),
    ToolCallStart { id: String, name: String },
    ToolCallDelta { id: String, arguments: String },
    ToolCallEnd { id: String },
    Usage(Usage),
    Done { stop: StopReason },
    Error(WireError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_hit_rate_counts_cached_share_of_input() {
        let usage = Usage {
            input: 300,
            cache_read: 700,
            ..Usage::default()
        };
        assert!((usage.cache_hit_rate() - 0.7).abs() < 1e-9);
        assert_eq!(Usage::default().cache_hit_rate(), 0.0);
    }
}
