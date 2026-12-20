mod budget;
mod calls;
pub mod compact;
mod draft;
pub mod fold;
mod hooked;
mod parallel;
mod room;
pub mod subagent;
mod summary;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;
use wick_wire::chat::{ChatRequest, request_body};
use wick_wire::{Client, ContentBlock, Endpoint, Message, StopReason, ToolSpec, Usage, WireError};

use crate::bus::{AgentEvent, Answer};
use crate::cache::CacheDoctor;
use crate::hooks::HookState;
use crate::permissions::Permissions;
use crate::session::SessionLog;

pub use budget::ContextBudget;
use draft::Draft;
pub use summary::{summary, summary_in};

const MAX_STEPS: usize = 200;
const MAX_NUDGES: usize = 2;
const NUDGE: &str = "[wick: your last reply had no answer and no tool call. Continue: call the tool you planned, or give the answer.]";
const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
];
const LONGEST_RETRY_WAIT: Duration = Duration::from_secs(60);

/// What the agent needs from whoever drives it: the print mode or the interactive interface.
pub trait Host {
    fn event(&mut self, event: AgentEvent);
    fn approve(&mut self, tool: &str, arguments: &Value, summary: &str) -> Answer;
    fn run_tool(&mut self, name: &str, arguments: &Value) -> ToolReply;

    /// A subagent finished; `run_tool` is not called for it, so a host that shows tool results
    /// shows this one here.
    fn subagent_done(&mut self, _summary: &str, _reply: &ToolReply) {}

    /// Runs tools that only read from other threads, so several run at once and one can start
    /// while the reply still streams. `None` runs every tool through `run_tool`, one by one.
    fn reader(&self) -> Option<Arc<dyn ToolRunner>> {
        None
    }

    /// A tool ran through `reader`; a host that shows tool results shows this one here.
    fn show_result(&mut self, _name: &str, _summary: &str, _reply: &ToolReply) {}
}

/// Runs a tool that only reads; safe to call from several threads at once.
pub trait ToolRunner: Send + Sync {
    fn run(&self, name: &str, arguments: &Value) -> ToolReply;
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolReply {
    pub text: String,
    pub is_error: bool,
    /// Images the tool returned; they go to the model after the text.
    pub images: Vec<ContentBlock>,
}

impl ToolReply {
    pub fn text(text: impl Into<String>, is_error: bool) -> Self {
        Self {
            text: text.into(),
            is_error,
            images: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ModelTarget {
    pub endpoint: Endpoint,
    pub model: String,
    pub max_tokens: Option<u32>,
    /// Send `cache_control` breakpoints; for providers that cache only where they are marked.
    pub cache_breakpoints: bool,
    /// How hard the model thinks; `None` leaves the server's default.
    pub effort: Option<wick_wire::Effort>,
    pub reasoning_field: wick_wire::ReasoningField,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TurnEnd {
    Answered {
        text: String,
    },
    Cancelled,
    Failed(WireError),
    StepLimit,
    /// A hook blocked the prompt or ended the turn; the reason is for the user.
    Blocked {
        reason: String,
    },
}

pub struct Agent {
    pub client: Client,
    pub target: ModelTarget,
    pub system: String,
    pub tools: Vec<ToolSpec>,
    pub permissions: Permissions,
    pub root: PathBuf,
    /// Where pasted images are kept.
    pub blobs: PathBuf,
    /// False once the server says the model does not take images.
    pub sees_images: bool,
    pub history: Vec<Message>,
    pub session: Option<SessionLog>,
    pub cancel: Arc<AtomicBool>,
    pub usage: Usage,
    pub hooks: HookState,
    /// True for an agent started by the `agent` tool; it cannot start another.
    pub subagent: bool,
    pub cache: CacheDoctor,
    /// The model's window and when to free room in it.
    pub budget: ContextBudget,
}

impl Agent {
    pub fn run_turn(&mut self, prompt: &str, host: &mut dyn Host) -> TurnEnd {
        self.run_turn_with(Message::user_text(prompt), host)
    }

    /// A turn that starts from a prepared message, for prompts with pasted images.
    pub fn run_turn_with(&mut self, message: Message, host: &mut dyn Host) -> TurnEnd {
        if !self.subagent {
            self.cancel.store(false, Ordering::Relaxed);
        }
        let started = Instant::now();
        let mut turn_usage = Usage::default();
        let usage_before = self.usage;
        let before = self.history.len();
        host.event(AgentEvent::TurnStart);
        let end = match self.submit(message, host) {
            Ok(message) => {
                self.remember(message, None);
                self.steps(host, &mut turn_usage)
            }
            Err(reason) => TurnEnd::Blocked { reason },
        };
        if end == TurnEnd::Cancelled && self.nothing_answered_since(before + 1) {
            self.history.truncate(before);
            if let Some(session) = &mut self.session {
                let _ = session.rewind(before);
            }
        }
        if !self.subagent {
            self.permissions.end_skills();
        }
        let elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        turn_usage.add(self.usage.since(usage_before).since(turn_usage));
        host.event(AgentEvent::TurnEnd {
            usage: turn_usage,
            elapsed_ms,
        });
        end
    }

    fn steps(&mut self, host: &mut dyn Host, turn_usage: &mut Usage) -> TurnEnd {
        let mut nudges = 0;
        let mut continued = 0;
        for _ in 0..MAX_STEPS {
            let (draft, early) = match self.reply_within_budget(host) {
                Ok(reply) => reply,
                Err(error) => return TurnEnd::Failed(error),
            };
            self.record_reply(&draft, turn_usage);
            if draft.stop == StopReason::Cancelled {
                return TurnEnd::Cancelled;
            }
            if draft.calls.is_empty() {
                let feedback = if draft.text.trim().is_empty() && nudges < MAX_NUDGES {
                    nudges += 1;
                    NUDGE.to_owned()
                } else if let Some(feedback) = self.stop_hook(host, &draft.text, continued) {
                    continued += 1;
                    feedback
                } else {
                    return TurnEnd::Answered { text: draft.text };
                };
                self.remember(Message::user_text(feedback), None);
                continue;
            }
            continued = 0;
            if let Some(end) = self.run_calls(host, &draft, early) {
                return end;
            }
        }
        TurnEnd::StepLimit
    }

    /// Counts the reply's tokens and keeps it in the history.
    fn record_reply(&mut self, draft: &Draft, turn_usage: &mut Usage) {
        turn_usage.add(draft.usage);
        self.usage.add(draft.usage);
        let message = draft.message();
        if !message.content.is_empty() {
            self.remember(message, Some(draft.usage));
            self.budget.measure(&self.history, draft.usage);
        }
    }

    /// Runs the reply's calls and keeps their results; `Some` when the turn ends with them.
    fn run_calls(
        &mut self,
        host: &mut dyn Host,
        draft: &Draft,
        early: Option<parallel::Speculation>,
    ) -> Option<TurnEnd> {
        let early = early.map(parallel::Speculation::into_started);
        let cut = draft.stop == StopReason::MaxTokens;
        let results = calls::run_all(self, host, &draft.calls, cut, early.unwrap_or_default());
        self.remember(results, None);
        self.show_hook_notices(host);
        if self.cancel.load(Ordering::Relaxed) {
            return Some(TurnEnd::Cancelled);
        }
        self.hooks
            .stopped
            .take()
            .map(|reason| TurnEnd::Blocked { reason })
    }

    fn request(&self, messages: &[Message], tools: &[ToolSpec]) -> Value {
        request_body(&ChatRequest {
            model: &self.target.model,
            system: &self.system,
            messages,
            tools,
            max_tokens: self.target.max_tokens,
            blobs: self.sees_images.then_some(self.blobs.as_path()),
            cache_breakpoints: self.target.cache_breakpoints,
            effort: self
                .target
                .effort
                .map(|effort| (effort, self.target.reasoning_field)),
            replay_reasoning: self.target.reasoning_field
                == wick_wire::ReasoningField::LocalTemplate,
        })
    }

    /// Sends `body` with the cache doctor watching: it compares the request with the last one
    /// and the reply's cached tokens with what could have been reused.
    fn send_checked(
        &mut self,
        host: &mut dyn Host,
        body: &Value,
        early: Option<&mut parallel::Speculation>,
    ) -> Result<Draft, WireError> {
        if let Some(line) = self.cache.before_request(body) {
            host.event(AgentEvent::CacheMiss(line));
        }
        let draft = self.stream_with_retries(host, body, early)?;
        if let Some(line) = self.cache.after_reply(draft.usage) {
            host.event(AgentEvent::CacheMiss(line));
        }
        Ok(draft)
    }

    fn stream_with_retries(
        &self,
        host: &mut dyn Host,
        body: &Value,
        mut early: Option<&mut parallel::Speculation>,
    ) -> Result<Draft, WireError> {
        let mut attempt = 0;
        loop {
            let events = self.client.stream_chat(
                &self.target.endpoint,
                body.clone(),
                Arc::clone(&self.cancel),
            );
            match draft::collect(&events, host, &self.cancel, early.as_deref_mut()) {
                Err(WireError::Transient {
                    message,
                    retry_after_ms,
                }) if attempt < RETRY_DELAYS.len() => {
                    let wait = retry_after_ms
                        .map_or(RETRY_DELAYS[attempt], Duration::from_millis)
                        .min(LONGEST_RETRY_WAIT);
                    attempt += 1;
                    host.event(AgentEvent::Notice(format!(
                        "{message}; retry {attempt} of {} in {}s",
                        RETRY_DELAYS.len(),
                        wait.as_secs()
                    )));
                    if self.wait_or_cancel(wait) {
                        return Ok(Draft::cancelled());
                    }
                }
                other => return other,
            }
        }
    }

    fn wait_or_cancel(&self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            if self.cancel.load(Ordering::Relaxed) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }

    /// A turn stopped before the model said anything is taken back whole, prompt included, so
    /// the next prompt does not inherit a request nobody answered.
    fn nothing_answered_since(&self, index: usize) -> bool {
        self.history[index.min(self.history.len())..]
            .iter()
            .all(|message| {
                message.role == wick_wire::Role::Assistant
                    && message.content.iter().all(|block| match block {
                        wick_wire::ContentBlock::Text { text } => text.trim().is_empty(),
                        wick_wire::ContentBlock::Thinking { .. } => true,
                        _ => false,
                    })
            })
    }

    fn remember(&mut self, message: Message, usage: Option<Usage>) {
        let model =
            (message.role == wick_wire::Role::Assistant).then_some(self.target.model.as_str());
        if let Some(session) = &mut self.session {
            let _ = session.message(&message, usage, model);
        }
        self.history.push(message);
    }
}

#[cfg(test)]
mod tests;
