//! The agents panel under the footer: the main conversation, then every subagent, workflow step
//! and background command of this session, with what each does now. ↓ on an empty input moves
//! into it, Enter shows one agent's own transcript above the input, `x` stops one.

mod intake;
mod keys;
mod rows;
mod viewing;

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use wick_agent::bus::Stopper;
use wick_wire::Usage;

use crate::pricing::Spend;

pub use intake::{StepNews, new_workflow, observe, step};
pub use keys::key;
pub use rows::lines;
pub use viewing::viewed_lines;

/// Finished agents stay in the panel this long; they leave when the next turn starts.
const RECENT: Duration = Duration::from_mins(15);

/// What the panel knows: the agents, the row the arrows point at and the agent on view.
#[derive(Default)]
pub struct Agents {
    entries: Vec<Entry>,
    /// The row the arrows point at while the panel has the keys; row 0 is main.
    focus: Option<usize>,
    viewing: Option<Key>,
    /// Workflow runs so far, so the steps of two runs never share a key.
    workflow_runs: usize,
    /// When the running tool started, for the Ctrl+B hint under a long command.
    tool_since: Option<Instant>,
    /// The viewed agent's session file as last read, kept while the file does not grow.
    log_cache: RefCell<Option<LogCache>>,
}

struct LogCache {
    path: PathBuf,
    size: u64,
    messages: Vec<wick_wire::Message>,
}

/// Which agent a row or the view is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Key {
    Subagent(u64),
    Step { run: usize, index: usize },
    Job(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    Waiting,
    Done,
    Failed,
    Stopped,
}

/// One subagent or workflow step and what it did.
struct Entry {
    key: Key,
    name: String,
    state: State,
    /// What it does now, as a short line: `Reading src/main.rs`.
    doing: String,
    started: Instant,
    ended: Option<Instant>,
    usage: Usage,
    spend: Spend,
    stop: Option<Stopper>,
    /// Its own session file, read for its transcript.
    log: Option<PathBuf>,
    /// The transcript built from its events, for an agent without a session file.
    lines: Vec<String>,
    /// The answer as it streams, until a line ends.
    partial: String,
}

impl Entry {
    fn new(key: Key, name: String, stop: Option<Stopper>, log: Option<PathBuf>) -> Self {
        Self {
            key,
            name,
            state: State::Running,
            doing: String::new(),
            started: Instant::now(),
            ended: None,
            usage: Usage::default(),
            spend: Spend::default(),
            stop,
            log,
            lines: Vec::new(),
            partial: String::new(),
        }
    }

    fn elapsed(&self) -> Duration {
        self.ended
            .unwrap_or_else(Instant::now)
            .duration_since(self.started)
    }

    fn is_running(&self) -> bool {
        matches!(self.state, State::Running | State::Waiting)
    }
}

impl Agents {
    fn entry_mut(&mut self, key: &Key) -> Option<&mut Entry> {
        self.entries.iter_mut().find(|entry| entry.key == *key)
    }

    fn entry(&self, key: &Key) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.key == *key)
    }

    /// Drops agents that ended long ago; called when a turn starts, so the panel does not
    /// change under the user's eyes.
    fn forget_old(&mut self) {
        self.entries
            .retain(|entry| entry.ended.is_none_or(|ended| ended.elapsed() < RECENT));
        if let Some(key) = &self.viewing
            && !matches!(key, Key::Job(_))
            && self.entry(key).is_none()
        {
            self.viewing = None;
        }
    }

    /// Stops every subagent and workflow step that still runs; the count stopped.
    fn stop_all(&mut self) -> usize {
        let mut stopped = 0;
        for entry in self.entries.iter().filter(|entry| entry.is_running()) {
            if let Some(stop) = &entry.stop {
                stop.stop();
                stopped += 1;
            }
        }
        stopped
    }

    /// The time the running tool has taken, for the Ctrl+B hint.
    pub fn tool_running_for(&self) -> Option<Duration> {
        self.tool_since.map(|since| since.elapsed())
    }
}

/// `1m 12s` or `33s`.
fn duration(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds < 60 {
        format!("{seconds}s")
    } else {
        format!("{}m {}s", seconds / 60, seconds % 60)
    }
}

#[cfg(test)]
mod tests;
