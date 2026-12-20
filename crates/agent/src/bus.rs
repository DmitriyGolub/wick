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
    ToolOutput {
        id: String,
        chunk: String,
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
    Compacted {
        before: u64,
        after: u64,
    },
    Notice(String),
    /// The cache doctor found why the server could not reuse its prompt cache.
    CacheMiss(String),
    TurnEnd {
        usage: Usage,
        elapsed_ms: u64,
    },
}

/// What the interface tells the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiCommand {
    Prompt(String),
    Answer { id: String, answer: Answer },
    Cancel,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Yes,
    Always,
    AlwaysInProject,
    No { reason: String },
}
