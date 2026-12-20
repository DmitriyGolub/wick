//! Hook points of the agent loop. The scripts behind them run in the plugins crate, which hands
//! the agent a [`Hooks`] value.

use std::path::Path;

use serde_json::Value;

/// One moment in the loop that a hook can watch or steer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HookEvent<'event> {
    SessionStart {
        /// `startup`, `resume`, `clear` or `compact`.
        source: &'event str,
    },
    UserPromptSubmit {
        prompt: &'event str,
    },
    PreToolUse {
        tool: &'event str,
        call_id: &'event str,
        input: &'event Value,
    },
    PostToolUse {
        tool: &'event str,
        call_id: &'event str,
        input: &'event Value,
        output: &'event str,
        is_error: bool,
    },
    Stop {
        /// True when a stop hook already sent the model back to work in this turn.
        active: bool,
        last_message: &'event str,
    },
}

/// Facts about the session every hook receives.
#[derive(Debug, Clone, Copy)]
pub struct HookSession<'session> {
    pub session_id: &'session str,
    pub transcript_path: Option<&'session Path>,
    pub cwd: &'session Path,
    pub permission_mode: &'session str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookDecision {
    Allow,
    Ask,
    Block,
}

/// What the hooks of one event decided together.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HookOutcome {
    pub decision: Option<HookDecision>,
    /// Why: for the model on a block, for the user on an ask.
    pub reason: String,
    /// A replacement for the tool input, from `PreToolUse`.
    pub input: Option<Value>,
    /// Text the model should see next.
    pub context: Vec<String>,
    /// Set when a hook asked to end the turn (`"continue": false`).
    pub stop: Option<String>,
    /// Lines for the user only.
    pub notices: Vec<String>,
}

pub trait Hooks: Send {
    fn run(&self, session: &HookSession, event: &HookEvent) -> HookOutcome;
}

/// The hooks of one agent and what they left for the next turn.
#[derive(Default)]
pub struct HookState {
    pub(crate) runner: Option<Box<dyn Hooks>>,
    pub(crate) context: Vec<String>,
    pub(crate) notices: Vec<String>,
    pub(crate) stopped: Option<String>,
}

impl HookState {
    pub fn new(runner: Box<dyn Hooks>) -> Self {
        Self {
            runner: Some(runner),
            ..Self::default()
        }
    }
}
