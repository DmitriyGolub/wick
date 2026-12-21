//! The parts of the interface's state, each with the fields that change together.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use wick_agent::bus::Answer;
use wick_tools::{Jobs, Skills};
use wick_wire::{RequestGate, Usage};

use crate::markdown::Markdown;
use crate::pricing::{Price, Spend};

/// A question from the agent that waits for a key.
pub struct Approval {
    pub reply: Sender<Answer>,
    pub tool: String,
    pub summary: String,
    pub preview: super::preview::Preview,
    pub asking_reason: bool,
    /// The answer the arrows point at in the list.
    pub selected: usize,
}

/// What the last lines in the scrollback were, to space the next ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    Prompt,
    Answer,
    Work,
}

/// The permission mode, and the modes to go back to: the one before `/plan`, and the one
/// before a `/review` turn.
#[derive(Default)]
pub struct Modes {
    pub current: String,
    pub before_plan: String,
    pub after_review: Option<wick_agent::permissions::Mode>,
    /// A mode picked while a turn has the session; the turn applies it before its next call.
    pub requested: super::host::RequestedMode,
}

/// The thought the model is having now: when it began and its last words.
pub struct Thinking {
    pub started: Instant,
    pub tail: String,
    /// The whole thought, for `[interface] thinking = "full"`.
    pub text: String,
}

/// The turn that runs now, or ran last: when it began, what it does and how far it got.
#[derive(Default)]
pub struct Turn {
    /// Set to stop the running turn; the agent shares it.
    pub cancel: Arc<AtomicBool>,
    pub started: Option<Instant>,
    /// Turns started in this session, to vary the working line.
    pub count: usize,
    pub tokens: u64,
    pub streamed_characters: usize,
    pub running_tool: Option<(String, String)>,
    /// When the running call began, for the time it shows.
    pub tool_started: Option<Instant>,
    /// Time the model spent streaming this turn, first to last piece of each reply, for tokens
    /// per second.
    pub streaming: std::time::Duration,
    pub first_delta: Option<Instant>,
    pub pieces: super::working::Pieces,
    pub last_delta: Option<Instant>,
    pub compacting: bool,
    /// The history's length before the turn, to tell whether it added anything.
    pub history_before: usize,
    pub last_prompt: String,
    /// What `/status` shows of the session, as it was when the turn took it.
    pub facts: Option<super::status::Facts>,
    /// The session file the turn writes, for Ctrl+O to read while the turn has the session.
    pub log: Option<std::path::PathBuf>,
}

/// The answer as it streams in: the unfinished line, the markdown state and the spacing.
#[derive(Default)]
pub struct Stream {
    pub partial: String,
    pub in_answer: bool,
    pub held_blanks: usize,
    pub markdown: Markdown,
    pub previous: Option<Block>,
    pub thinking: Option<Thinking>,
    /// Thoughts go to the scrollback whole, not as one line; Alt+T flips it.
    pub full_thinking: bool,
    /// Calls that only looked around, waiting to go to the scrollback as one block.
    pub exploring: super::explore::Exploring,
    /// A call is already in the scrollback since the last answer; the next one gets a blank
    /// line above it.
    pub step_shown: bool,
    /// The running `/` command's echo, and how the scrollback ends.
    pub echo: super::echo::Echo,
}

/// What the session used and cost, and how full the context is.
pub struct Meter {
    pub usage: Usage,
    pub spend: Spend,
    pub price: Option<Price>,
    pub context: u64,
    /// Input and cached tokens of the last request.
    pub last_prompt: u64,
    pub opened: Instant,
    /// The provider sent a usage block; until it does, the counts are estimated from text.
    pub reported: bool,
    /// The context passed the warning share and the warning was shown.
    pub warned: bool,
    pub requests: super::cost::Requests,
}

impl Default for Meter {
    fn default() -> Self {
        Self {
            usage: Usage::default(),
            spend: Spend::default(),
            price: None,
            context: 0,
            last_prompt: 0,
            opened: Instant::now(),
            reported: false,
            warned: false,
            requests: super::cost::Requests::default(),
        }
    }
}

impl Meter {
    /// How full the context is: a share of the window when it is known, else the token count.
    pub fn context_label(&self, window: Option<u64>) -> String {
        match window.filter(|window| *window > 0) {
            Some(window) => format!("{}%", self.context * 100 / window),
            None => crate::render::thousands(self.context),
        }
    }
}

/// The model in use and what is known about it.
#[derive(Default)]
pub struct Model {
    pub name: String,
    pub window: Option<u64>,
    pub sees_images: Option<bool>,
    pub compact_at: Option<f64>,
    /// The numbered list `/model` showed last, for `/model N`.
    pub choices: Vec<String>,
}

/// What runs beside the conversation and outlives a turn.
pub struct Services {
    pub skills: Arc<Skills>,
    /// Set while another program has the terminal, so the key reader leaves it alone.
    pub keys_paused: Arc<AtomicBool>,
    pub requests: RequestGate,
    pub mcp: crate::mcp::Mcp,
    /// The media backends, shared with the turn thread.
    pub media: crate::setup::MediaSlot,
    /// What a long tool is doing now, written by the tool.
    pub progress: Arc<Mutex<String>>,
    /// Commands the model started in the background; they stop when wick leaves.
    pub jobs: Arc<Jobs>,
    pub browser: Arc<wick_tools::browser::Browser>,
    pub remote: Option<crate::remote::Remote>,
    /// News of a newer wick.
    pub update: Option<String>,
    pub statusline: super::statusline::StatusLine,
    /// The steps the model listed with the `plan` tool.
    pub plan: Arc<Mutex<Vec<wick_tools::PlanItem>>>,
}

/// The list above the input: the picked line, the text it was closed at, the project's files.
#[derive(Default)]
pub struct Completion {
    pub index: usize,
    pub closed_at: Option<String>,
    pub files: Vec<String>,
    /// What a command such as `/model` or `/resume` takes, picked from the same list.
    pub arguments: Option<Arguments>,
    /// `?` on an empty input shows the keys in the list's place until the next key.
    pub keys_shown: bool,
    /// A command put its list back in the input after a pick; the next pick starts here.
    pub reopened_at: Option<usize>,
}

/// The values one command takes; empty while they are still being asked for.
pub struct Arguments {
    pub command: &'static str,
    pub choices: Vec<super::completion::Choice>,
    /// More text each choice is found by, beside its name and note, such as every prompt of a
    /// conversation; empty when there is none.
    pub searched: Vec<String>,
}

/// What the interface remembers to explain the next question or the input.
#[derive(Debug, Default)]
pub struct Hints {
    /// Why the sandbox stopped the last command, for the question to run it without.
    pub sandbox_reason: Option<String>,
    /// The prompt `/undo` put back in the input; a line says so while the input still holds it
    /// untouched, and `/` typed then starts a command in its place.
    pub undone_prompt: Option<String>,
    /// Ctrl+T shows the whole todo list above the input.
    pub todos_shown: bool,
    /// An `agent` call runs: its line is shown and the calls it makes go under it.
    pub subagent: bool,
    /// The model answered in plan mode: Enter on an empty input carries the plan out.
    pub plan_offer: bool,
    /// The last call whose output was cut, as the transcript names it, for Ctrl+O to open at.
    pub last_cut: Option<String>,
    /// The way to go on after a plan the arrows point at.
    pub plan_choice: usize,
    /// A yes-or-no question about something the user asked for.
    pub asking: Option<super::asks::Ask>,
    /// `/login` waits for a key or an address in the input.
    pub login: Option<super::onboarding::Login>,
    /// Since when `/login local` waits for a local server to answer.
    pub waiting_local: Option<Instant>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_context_reads_as_a_share_only_when_the_window_is_known() {
        let meter = Meter {
            context: 32_768,
            ..Meter::default()
        };
        assert_eq!(meter.context_label(Some(131_072)), "25%");
        assert_eq!(meter.context_label(Some(0)), "32.8k");
        assert_eq!(meter.context_label(None), "32.8k");
    }
}
