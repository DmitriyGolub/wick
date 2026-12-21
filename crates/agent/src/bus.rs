//! The events the agent sends to its interface and the answers it gets back.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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
    /// What a subagent did, under the id it got when it started.
    Subagent {
        id: u64,
        news: SubagentNews,
    },
}

/// A subagent's start, every event it sends, and its end.
#[derive(Debug, Clone, PartialEq)]
pub enum SubagentNews {
    Started {
        name: String,
        task: String,
        /// Its own session file, when the parent keeps one.
        log: Option<PathBuf>,
        stop: Stopper,
    },
    Event(Box<AgentEvent>),
    Ended(SubagentEnding),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubagentEnding {
    Answered,
    Stopped,
    Failed(String),
}

/// A stop flag one agent owns; the interface sets it to stop that agent alone.
#[derive(Debug, Clone, Default)]
pub struct Stopper(Arc<AtomicBool>);

impl Stopper {
    pub fn new(flag: Arc<AtomicBool>) -> Self {
        Self(flag)
    }

    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

impl PartialEq for Stopper {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    Yes,
    Always,
    AlwaysInProject,
    No { reason: String },
}
