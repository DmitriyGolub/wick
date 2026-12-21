//! Runs a workflow on its own thread: the steps of a stage as subagents on threads of their own,
//! stage after stage, each later step with the answers of the earlier ones. Approvals from steps
//! that run together are asked one at a time. The session comes back with the answers.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use wick_agent::bus::{AgentEvent, Answer, Stopper};
use wick_agent::{Agent, Host, ToolReply, ToolRunner, TurnEnd};
use wick_plugins::mcp::Servers;
use wick_tools::ToolContext;
use wick_wire::{ContentBlock, Message as Prompt, Role, StreamEvent, Usage};

use super::super::host::{Background, Message, Session};
use super::format::Stage;

/// Characters of one step's answer passed on to later steps and to the conversation.
const ANSWER_CHARS: usize = 8000;
const BRIEF: &str = "[wick: you are one step of a workflow, run as a subagent. Do the task below \
on your own, then answer with what later steps and the user need: findings, file paths with line \
numbers, decisions, what you could not do. Your answer is all that is passed on; your tool output \
is not. Do not start other subagents.]";

/// What one step ended with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub name: String,
    pub answer: Result<String, String>,
}

/// How a step's state changed, for the list under the input and the agents panel.
pub enum Progress {
    Started(Stopper),
    Doing(String),
    /// Any event of the step, for its own transcript in the agents panel.
    Event(AgentEvent),
    Finished(bool),
}

/// How often the steps look whether the whole run was stopped.
const FOLLOW_RUN: std::time::Duration = std::time::Duration::from_millis(50);

/// Runs `stages` with `arguments` on a new thread; `finish` gets the session and the outcomes.
pub fn start(
    session: Box<Session>,
    stages: Vec<Stage>,
    arguments: String,
    sender: Sender<Message>,
    finish: fn(&mut super::super::Interface, Box<Session>, &[Outcome]),
) {
    std::thread::spawn(move || {
        let mut session = session;
        let history = session.agent.history.len();
        session.checkpoints.begin_turn(history);
        session.checkpoints.before_change();
        let shared = Shared {
            config: crate::config::load_or_default(),
            approvals: Arc::new(Mutex::new(())),
            arguments,
            sender: sender.clone(),
        };
        let mut outcomes: Vec<Outcome> = Vec::new();
        for stage in &stages {
            run_stage(&mut session, stage, &shared, &mut outcomes);
            if session.agent.cancel.load(Ordering::Relaxed) {
                break;
            }
        }
        let done: Background = Box::new(move |interface| finish(interface, session, &outcomes));
        let _ = sender.send(Message::Background(done));
    });
}

/// What every step of a run shares.
struct Shared {
    config: crate::config::Config,
    approvals: Arc<Mutex<()>>,
    arguments: String,
    sender: Sender<Message>,
}

/// Runs the stage's steps at once and adds their outcomes when all have ended.
fn run_stage(session: &mut Session, stage: &Stage, shared: &Shared, outcomes: &mut Vec<Outcome>) {
    let earlier = earlier_answers(outcomes);
    let first = outcomes.len();
    let flags: Vec<Arc<AtomicBool>> = stage.steps.iter().map(|_| Arc::default()).collect();
    let finished = follow_run(Arc::clone(&session.agent.cancel), flags.clone());
    let threads: Vec<_> = stage
        .steps
        .iter()
        .zip(&flags)
        .enumerate()
        .map(|(offset, (step, flag))| {
            let host = StepHost {
                index: first + offset,
                sender: shared.sender.clone(),
                tools: Arc::clone(&session.tools),
                servers: session.servers.clone(),
                approvals: Arc::clone(&shared.approvals),
                cancel: Arc::clone(flag),
            };
            let agent = step_agent(&session.agent, &shared.config, Arc::clone(flag));
            let task = format!("{}{earlier}", step.task(&shared.arguments));
            let name = step.name.clone();
            std::thread::spawn(move || run_step(agent, host, name, &task))
        })
        .collect();
    for thread in threads {
        let (outcome, usage) = thread.join().unwrap_or_else(|_| {
            let failed = Outcome {
                name: String::new(),
                answer: Err("the step stopped unexpectedly".into()),
            };
            (failed, Usage::default())
        });
        session.agent.usage.add(usage);
        outcomes.push(outcome);
    }
    finished.store(true, Ordering::Relaxed);
}

/// Passes a stop of the whole run on to each step's own flag until the stage ends; the
/// returned flag ends the watch.
fn follow_run(run: Arc<AtomicBool>, steps: Vec<Arc<AtomicBool>>) -> Arc<AtomicBool> {
    let finished = Arc::new(AtomicBool::new(false));
    let watching = Arc::clone(&finished);
    std::thread::spawn(move || {
        while !watching.load(Ordering::Relaxed) {
            if run.load(Ordering::Relaxed) {
                for step in &steps {
                    step.store(true, Ordering::Relaxed);
                }
            }
            std::thread::sleep(FOLLOW_RUN);
        }
    });
    finished
}

/// A fresh agent on the session's model, tools, permissions and hooks, with its own stop flag.
fn step_agent(parent: &Agent, config: &crate::config::Config, cancel: Arc<AtomicBool>) -> Agent {
    let hooks = crate::setup::hooks(config, &cancel).unwrap_or_default();
    Agent {
        client: parent.client.clone(),
        target: parent.target.clone(),
        system: parent.system.clone(),
        tools: parent.tools.clone(),
        permissions: parent.permissions.clone(),
        root: parent.root.clone(),
        blobs: parent.blobs.clone(),
        sees_images: parent.sees_images,
        history: Vec::new(),
        session: None,
        cancel,
        usage: Usage::default(),
        hooks,
        subagent: true,
        cache: wick_agent::cache::CacheDoctor::default(),
        budget: wick_agent::ContextBudget::new(parent.budget.window, parent.budget.compact_at),
    }
}

fn run_step(mut agent: Agent, mut host: StepHost, name: String, task: &str) -> (Outcome, Usage) {
    host.progress(Progress::Started(Stopper::new(Arc::clone(&agent.cancel))));
    let prompt = Prompt {
        role: Role::User,
        content: vec![
            ContentBlock::Text { text: BRIEF.into() },
            ContentBlock::Text { text: task.into() },
        ],
    };
    let answer = match agent.run_turn_with(prompt, &mut host) {
        TurnEnd::Answered { text } => Ok(clip(&text)),
        TurnEnd::Cancelled => Err("stopped".to_owned()),
        TurnEnd::StepLimit => Err("stopped after too many steps".to_owned()),
        TurnEnd::Blocked { reason } => Err(format!("a hook stopped it: {reason}")),
        TurnEnd::Failed(
            wick_wire::WireError::Permanent { message, .. }
            | wick_wire::WireError::Transient { message, .. },
        ) => Err(message),
    };
    host.progress(Progress::Finished(answer.is_ok()));
    (Outcome { name, answer }, agent.usage)
}

/// The answers so far, for the steps of the next stage.
fn earlier_answers(outcomes: &[Outcome]) -> String {
    let answered: Vec<String> = outcomes
        .iter()
        .filter_map(|outcome| {
            let answer = outcome.answer.as_ref().ok()?;
            Some(format!("## {}\n{answer}", outcome.name))
        })
        .collect();
    if answered.is_empty() {
        String::new()
    } else {
        format!(
            "\n\nThe earlier steps answered:\n\n{}",
            answered.join("\n\n")
        )
    }
}

fn clip(text: &str) -> String {
    if text.len() <= ANSWER_CHARS {
        return text.trim().to_owned();
    }
    let end = text.floor_char_boundary(ANSWER_CHARS);
    format!(
        "{}\n[… the rest of the answer was cut …]",
        text[..end].trim()
    )
}

/// Runs a step's tools and sends its progress and questions to the interface.
struct StepHost {
    index: usize,
    sender: Sender<Message>,
    tools: Arc<ToolContext>,
    servers: Servers,
    approvals: Arc<Mutex<()>>,
    cancel: Arc<AtomicBool>,
}

impl StepHost {
    fn progress(&self, progress: Progress) {
        let index = self.index;
        let update: Background =
            Box::new(move |interface| super::progressed(interface, index, progress));
        let _ = self.sender.send(Message::Background(update));
    }

    fn usage(&self, usage: Usage) {
        let update: Background = Box::new(move |interface| {
            interface.meter.usage.add(usage);
            interface.meter.spend.add(&usage, interface.meter.price);
        });
        let _ = self.sender.send(Message::Background(update));
    }
}

impl Host for StepHost {
    fn event(&mut self, event: AgentEvent) {
        match &event {
            AgentEvent::ToolStart { name, summary, .. } => {
                self.progress(Progress::Doing(format!("{name} {summary}")));
            }
            AgentEvent::Stream(StreamEvent::Usage(usage)) => self.usage(*usage),
            _ => {}
        }
        self.progress(Progress::Event(event));
    }

    fn approve(&mut self, tool: &str, arguments: &Value, summary: &str) -> Answer {
        let stopped = Answer::No {
            reason: "the user stopped the workflow".into(),
        };
        let Ok(_one_at_a_time) = self.approvals.lock() else {
            return stopped;
        };
        if self.cancel.load(Ordering::Relaxed) {
            return stopped;
        }
        let (reply, answer) = channel();
        let question = Message::Approve {
            tool: tool.to_owned(),
            summary: crate::render::with_media_note(tool, arguments, summary, &self.tools),
            preview: super::super::preview::of(tool, arguments, &self.tools),
            reply,
        };
        if self.sender.send(question).is_err() {
            return stopped;
        }
        answer.recv().unwrap_or(stopped)
    }

    fn run_tool(&mut self, name: &str, arguments: &Value) -> ToolReply {
        crate::reader::run_tool(name, arguments, &self.tools, &self.servers)
    }

    fn reader(&self) -> Option<Arc<dyn ToolRunner>> {
        Some(crate::reader::Reader::shared(&self.tools, &self.servers))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_steps_get_the_answers_and_failures_are_left_out() {
        let outcomes = [
            Outcome {
                name: "Security".into(),
                answer: Ok("no findings".into()),
            },
            Outcome {
                name: "Tests".into(),
                answer: Err("stopped".into()),
            },
        ];
        assert_eq!(
            earlier_answers(&outcomes),
            "\n\nThe earlier steps answered:\n\n## Security\nno findings"
        );
        assert_eq!(earlier_answers(&outcomes[1..]), "");
        let long = "é".repeat(ANSWER_CHARS);
        assert!(clip(&long).ends_with("cut …]"));
    }
}
