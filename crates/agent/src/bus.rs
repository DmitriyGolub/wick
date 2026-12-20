//! The events the agent sends to its interface and the answers it gets back.

use wick_wire::{StreamEvent, Usage};

/// What the agent tells the interface. One channel, one enum.
#[derive(Debug, Clone, PartialEq)]
pub enum AgentEvent {
    TurnStart,
    Stream(StreamEvent),
    ToolStart {
        id: String,
        name: String,
        summary: String,
    },
    ToolEnd {
        id: String,
        is_error: bool,
    },
    Approval {
        id: String,
        tool: String,
        summary: String,
    },
    Notice(String),
    /// The cache doctor found why the server could not reuse its prompt cache.
    CacheMiss(String),
    TurnEnd {
        usage: Usage,
        elapsed_ms: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Yes,
    Always,
    AlwaysInProject,
    No { reason: String },
}
