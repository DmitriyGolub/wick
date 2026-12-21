//! The `agent` tool: a task handed to a fresh agent loop that works on its own and returns only
//! its answer, so the parent's context gets the findings without the tool output behind them.
//!
//! By default the subagent starts from the parent's history, the same prompt the parent just
//! sent. A local server that keeps one prompt cache then reuses it for the subagent and again for
//! the parent afterwards; a subagent with an empty history would push the parent's cache out.
//! The subagent gets the same system prompt, tools and permissions, and cannot start another.

use std::sync::Arc;

use serde_json::{Value, json};
use wick_wire::{ContentBlock, Message, Role, StreamEvent, ToolSpec};

use super::{Agent, Host, ToolReply, TurnEnd};
use crate::bus::{AgentEvent, Answer};
use crate::session::SessionLog;

/// Keeps user and assistant turns alternating before the brief: strict chat templates of some
/// local models refuse two user messages in a row.
const HANDOVER: &str = "I will hand this part to a subagent.";

pub const NAME: &str = "agent";
/// The answer handed back is cut to this many characters, start and end kept.
const ANSWER_CHARS: usize = 8000;
const BRIEF: &str = "[wick: you are a subagent. Do the task below on your own, then answer with what the agent that started you needs: findings, file paths with line numbers, decisions, what you could not do. Your answer is all it will see; your tool output is not passed on. Do not start other subagents.]";

pub fn spec() -> ToolSpec {
    ToolSpec {
        name: NAME.into(),
        description: "Hand a self-contained task to a subagent, such as searching the code for how something works or reading many files to answer one question. It works with the same tools and returns only its answer, which keeps long tool output out of this conversation. Use it for exploration that would take many reads; do small lookups yourself.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "task": {
                    "type": "string",
                    "description": "What to do and what to report back, complete enough to act on."
                },
                "fork": {
                    "type": "boolean",
                    "description": "Start from this conversation (default true). False starts with only the task."
                }
            },
            "required": ["task"]
        }),
    }
}

impl Agent {
    pub(super) fn run_subagent(&mut self, host: &mut dyn Host, arguments: &Value) -> ToolReply {
        if self.subagent {
            return refused("a subagent cannot start another subagent; do the work yourself");
        }
        let Some(task) = arguments["task"]
            .as_str()
            .filter(|task| !task.trim().is_empty())
        else {
            return refused("the task is empty");
        };
        let history = self.forked_history(arguments["fork"].as_bool().unwrap_or(true));
        let session = self.subagent_log(task, &history);
        let mut child = self.child(history, session);
        let message = Message {
            role: Role::User,
            content: vec![
                ContentBlock::Text { text: BRIEF.into() },
                ContentBlock::Text { text: task.into() },
            ],
        };
        let end = child.run_turn_with(message, &mut Relay { parent: host });
        self.hooks.runner = child.hooks.runner.take();
        self.cache.shared_with_subagent();
        self.usage.add(child.usage);
        self.permissions = child.permissions;
        match end {
            TurnEnd::Answered { text } => ToolReply::text(clip(&text), false),
            TurnEnd::Cancelled => refused("the subagent was stopped by the user"),
            TurnEnd::StepLimit => refused("the subagent stopped after too many steps"),
            TurnEnd::Blocked { reason } => {
                refused(&format!("a hook stopped the subagent: {reason}"))
            }
            TurnEnd::Failed(
                wick_wire::WireError::Permanent { message, .. }
                | wick_wire::WireError::Transient { message, .. },
            ) => refused(&format!("the subagent failed: {message}")),
        }
    }

    /// A fresh agent on the same model, tools and permissions; it borrows the hook runner until
    /// it is done.
    fn child(&mut self, history: Vec<Message>, session: Option<SessionLog>) -> Agent {
        Agent {
            client: self.client.clone(),
            target: self.target.clone(),
            system: self.system.clone(),
            tools: self.tools.clone(),
            permissions: self.permissions.clone(),
            root: self.root.clone(),
            blobs: self.blobs.clone(),
            sees_images: self.sees_images,
            history,
            session,
            cancel: Arc::clone(&self.cancel),
            usage: wick_wire::Usage::default(),
            hooks: crate::hooks::HookState {
                runner: self.hooks.runner.take(),
                ..crate::hooks::HookState::default()
            },
            subagent: true,
            cache: crate::cache::CacheDoctor::default(),
            budget: crate::ContextBudget::new(self.budget.window, self.budget.compact_at),
        }
    }

    /// The parent's history without its current reply, so the subagent shares its cached
    /// prompt; an assistant line keeps the turns alternating before the brief.
    fn forked_history(&self, fork: bool) -> Vec<Message> {
        if !fork {
            return Vec::new();
        }
        let mut history = self.history[..self.history.len().saturating_sub(1)].to_vec();
        if history
            .last()
            .is_some_and(|message| message.role == Role::User)
        {
            history.push(Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text {
                    text: HANDOVER.into(),
                }],
            });
        }
        history
    }

    /// The subagent's own session file, in a folder named after the parent's session, so its
    /// steps can be read later but `/resume` does not list it. Forked history goes in first as
    /// one compaction, so message counts match the parent's.
    fn subagent_log(&self, task: &str, history: &[Message]) -> Option<SessionLog> {
        let parent = self.session.as_ref()?;
        let folder = parent.path.with_extension("");
        let number = std::fs::read_dir(&folder).map_or(0, Iterator::count) + 1;
        let header = json!({
            "subagent_of": parent.path.file_stem()?.to_string_lossy(),
            "task": task,
            "cwd": self.root,
            "model": self.target.model,
        });
        let mut log = SessionLog::create(&folder, &format!("agent-{number}"), header).ok()?;
        if !history.is_empty() {
            log.compaction(history, 0).ok()?;
        }
        Some(log)
    }
}

/// Passes the subagent's tool calls, approvals and token counts to the parent's host; its text
/// stays inside.
struct Relay<'parent> {
    parent: &'parent mut dyn Host,
}

impl Host for Relay<'_> {
    fn event(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::ToolStart { .. }
            | AgentEvent::ToolEnd { .. }
            | AgentEvent::Approval { .. }
            | AgentEvent::CacheMiss(_)
            | AgentEvent::Stream(StreamEvent::Usage(_)) => self.parent.event(event),
            _ => {}
        }
    }

    fn approve(&mut self, tool: &str, arguments: &Value, summary: &str) -> Answer {
        self.parent.approve(tool, arguments, summary)
    }

    fn run_tool(&mut self, name: &str, arguments: &Value) -> ToolReply {
        self.parent.run_tool(name, arguments)
    }

    fn subagent_done(&mut self, summary: &str, reply: &ToolReply) {
        self.parent.subagent_done(summary, reply);
    }

    fn reader(&self) -> Option<Arc<dyn super::ToolRunner>> {
        self.parent.reader()
    }

    fn show_result(&mut self, name: &str, summary: &str, reply: &ToolReply) {
        self.parent.show_result(name, summary, reply);
    }

    fn requested_mode(&mut self) -> Option<crate::permissions::Mode> {
        self.parent.requested_mode()
    }
}

fn refused(text: &str) -> ToolReply {
    ToolReply::text(text, true)
}

fn clip(text: &str) -> String {
    if text.len() <= ANSWER_CHARS {
        return text.to_owned();
    }
    let half = ANSWER_CHARS / 2;
    let head = text.floor_char_boundary(half);
    let tail = text.ceil_char_boundary(text.len() - half);
    format!(
        "{}\n[… {} characters of the answer cut …]\n{}",
        &text[..head],
        tail - head,
        &text[tail..]
    )
}
