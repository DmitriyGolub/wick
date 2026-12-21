//! The `agent` tool: a task handed to a fresh agent loop that works on its own and returns only
//! its answer, so the parent's context gets the findings without the tool output behind them.
//!
//! By default the subagent starts from the parent's history, the same prompt the parent just
//! sent. A local server that keeps one prompt cache then reuses it for the subagent and again for
//! the parent afterwards; a subagent with an empty history would push the parent's cache out.
//! The subagent gets the same system prompt, tools and permissions, and cannot start another.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use wick_wire::{ContentBlock, Message, Role, StreamEvent, ToolSpec};

use super::{Agent, Host, ToolReply, TurnEnd};
use crate::bus::{AgentEvent, Answer, Stopper, SubagentEnding, SubagentNews};
use crate::session::SessionLog;

/// Ids for subagents, unique in this process.
static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// How often a subagent looks whether its parent was stopped.
const FOLLOW_PARENT: Duration = Duration::from_millis(50);
/// Words of the task that name a subagent started without a name.
const NAME_WORDS: usize = 4;
const NAME_CHARACTERS: usize = 32;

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
        description: "Give a self-contained task, such as exploring code across many files, to a subagent with your tools. Only its answer comes back, which keeps long tool output out of this conversation. Do small lookups yourself.".into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "task": {
                    "type": "string",
                    "description": "What to do and what to report."
                },
                "name": {
                    "type": "string",
                    "description": "Two to four words naming the task for the user."
                },
                "fork": {
                    "type": "boolean",
                    "description": "Start from this conversation (default true)."
                }
            },
            "required": ["task"]
        }),
    }
}

impl Agent {
    /// Runs the subagent under its own stop flag, which also follows the parent's, and tells
    /// the host when it starts, what it does and how it ends.
    pub(super) fn run_subagent(
        &mut self,
        host: &mut dyn Host,
        arguments: &Value,
        summary: &str,
    ) -> ToolReply {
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
        let log = session.as_ref().map(|log| log.path.clone());
        let mut child = self.child(history, session);
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        host.event(AgentEvent::Subagent {
            id,
            news: SubagentNews::Started {
                name: short_name(arguments["name"].as_str(), task),
                task: task.to_owned(),
                log,
                stop: Stopper::new(Arc::clone(&child.cancel)),
            },
        });
        let mut relay = Relay {
            parent: host,
            id,
            stop: Arc::clone(&child.cancel),
        };
        let end = self.run_child(&mut child, task, &mut relay);
        self.hooks.runner = child.hooks.runner.take();
        self.cache.shared_with_subagent();
        self.usage.add(child.usage);
        self.permissions = child.permissions;
        let (reply, ending) = reply_for(end);
        host.subagent_done(summary, &reply);
        host.event(AgentEvent::Subagent {
            id,
            news: SubagentNews::Ended(ending),
        });
        reply
    }

    /// Runs the child's turn while a thread passes a stop of the parent on to it.
    fn run_child(&self, child: &mut Agent, task: &str, relay: &mut Relay<'_>) -> TurnEnd {
        let message = Message {
            role: Role::User,
            content: vec![
                ContentBlock::Text { text: BRIEF.into() },
                ContentBlock::Text { text: task.into() },
            ],
        };
        let finished = AtomicBool::new(false);
        let (parent, own) = (&self.cancel, Arc::clone(&child.cancel));
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !finished.load(Ordering::Relaxed) {
                    if parent.load(Ordering::Relaxed) {
                        own.store(true, Ordering::Relaxed);
                    }
                    std::thread::sleep(FOLLOW_PARENT);
                }
            });
            let end = child.run_turn_with(message, relay);
            finished.store(true, Ordering::Relaxed);
            end
        })
    }

    /// A fresh agent on the same model, tools and permissions; it borrows the hook runner until
    /// it is done.
    fn child(&mut self, history: Vec<Message>, session: Option<SessionLog>) -> Agent {
        Agent {
            client: self.client.for_helper(),
            target: self.target.clone(),
            system: self.system.clone(),
            tools: self.tools.clone(),
            permissions: self.permissions.clone(),
            root: self.root.clone(),
            blobs: self.blobs.clone(),
            sees_images: self.sees_images,
            history,
            session,
            cancel: Arc::new(AtomicBool::new(false)),
            usage: wick_wire::Usage::default(),
            hooks: crate::hooks::HookState {
                runner: self.hooks.runner.take(),
                ..crate::hooks::HookState::default()
            },
            subagent: true,
            cache: crate::cache::CacheDoctor::default(),
            budget: crate::ContextBudget::new(self.budget.window, self.budget.compact_at),
            loops: self.loops,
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

/// Passes every event of the subagent under its id, so a host can follow it apart, then its
/// tool calls, approvals and token counts as they are.
struct Relay<'parent> {
    parent: &'parent mut dyn Host,
    id: u64,
    /// The subagent's own stop flag, which also ends the tool it runs.
    stop: Arc<AtomicBool>,
}

impl Host for Relay<'_> {
    fn event(&mut self, event: AgentEvent) {
        let passed = matches!(
            event,
            AgentEvent::ToolStart { .. }
                | AgentEvent::ToolEnd { .. }
                | AgentEvent::Approval { .. }
                | AgentEvent::CacheMiss(_)
                | AgentEvent::Stream(StreamEvent::Usage(_))
        )
        .then(|| event.clone());
        self.parent.event(AgentEvent::Subagent {
            id: self.id,
            news: SubagentNews::Event(Box::new(event)),
        });
        if let Some(passed) = passed {
            self.parent.event(passed);
        }
    }

    fn approve(&mut self, tool: &str, arguments: &Value, summary: &str) -> Answer {
        self.parent.approve(tool, arguments, summary)
    }

    fn run_tool(&mut self, name: &str, arguments: &Value) -> ToolReply {
        self.parent.run_tool_stopped_by(name, arguments, &self.stop)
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

/// What the parent gets back for how the subagent's turn ended, and the ending for the host.
fn reply_for(end: TurnEnd) -> (ToolReply, SubagentEnding) {
    let failed = |text: String| (refused(&text), SubagentEnding::Failed(text));
    match end {
        TurnEnd::Answered { text } => (
            ToolReply::text(clip(&text), false),
            SubagentEnding::Answered,
        ),
        TurnEnd::Cancelled => (
            refused("the subagent was stopped by the user"),
            SubagentEnding::Stopped,
        ),
        TurnEnd::StepLimit => failed("the subagent stopped after too many steps".into()),
        TurnEnd::Looping { reason } => {
            failed(format!("the subagent went round in circles: {reason}"))
        }
        TurnEnd::Blocked { reason } => failed(format!("a hook stopped the subagent: {reason}")),
        TurnEnd::Failed(
            wick_wire::WireError::Permanent { message, .. }
            | wick_wire::WireError::Transient { message, .. },
        ) => failed(format!("the subagent failed: {message}")),
    }
}

/// The name the model gave, or the first words of the task.
pub fn short_name(given: Option<&str>, task: &str) -> String {
    let source = given
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(
            || {
                task.split_whitespace()
                    .take(NAME_WORDS)
                    .collect::<Vec<_>>()
                    .join(" ")
            },
            str::to_owned,
        );
    let mut name: String = source.chars().take(NAME_CHARACTERS).collect();
    if source.chars().count() > NAME_CHARACTERS {
        name.push('…');
    }
    name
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
