//! What the panel learns from the agent's events and from workflow steps.

use std::time::Instant;

use wick_agent::bus::{AgentEvent, Stopper, SubagentEnding, SubagentNews};
use wick_wire::StreamEvent;

use super::{Entry, Key, State};
use crate::clock::duration;
use crate::interactive::Interface;
use crate::render;
use crate::spend::Kind;
use crate::style::Color;

/// Lines of an agent's own transcript kept from its events.
const MOST_LINES: usize = 400;

/// Looks at every event before the transcript does: subagent news goes to its row, and the
/// start of a tool is timed for the Ctrl+B hint.
pub fn observe(interface: &mut Interface, event: &AgentEvent) {
    match event {
        AgentEvent::Subagent { id, news } => subagent(interface, *id, news),
        AgentEvent::Stream(StreamEvent::Usage(usage)) => {
            if !interface.spending.was_relayed(*usage) {
                let model = interface.model.name.clone();
                let price = interface.meter.price;
                interface.spending.record(&model, Kind::Main, *usage, price);
            }
        }
        AgentEvent::ToolStart { .. } => interface.agents.tool_since = Some(Instant::now()),
        AgentEvent::ToolEnd { .. } => interface.agents.tool_since = None,
        AgentEvent::TurnStart => interface.agents.forget_old(),
        _ => {}
    }
}

fn subagent(interface: &mut Interface, id: u64, news: &SubagentNews) {
    let key = Key::Subagent(id);
    match news {
        SubagentNews::Started {
            name, log, stop, ..
        } => {
            let entry = Entry::new(key, name.clone(), Some(stop.clone()), log.clone());
            interface.agents.entries.push(entry);
        }
        SubagentNews::Event(event) => {
            let price = interface.meter.price;
            if let AgentEvent::Stream(StreamEvent::Usage(usage)) = **event {
                let model = interface.model.name.clone();
                interface.spending.record_relayed(&model, usage, price);
            }
            if let Some(entry) = interface.agents.entry_mut(&key) {
                apply(entry, event, price, interface.painter);
            }
        }
        SubagentNews::Ended(ending) => {
            let state = match ending {
                SubagentEnding::Answered => State::Done,
                SubagentEnding::Stopped => State::Stopped,
                SubagentEnding::Failed(_) => State::Failed,
            };
            let line = end(interface, &key, state);
            interface.finished.extend(line);
        }
    }
}

/// How a workflow step changed: it started with its stop flag, sent an event, or ended.
pub enum StepNews {
    Started(Stopper),
    Event(AgentEvent),
    Finished(bool),
}

/// A workflow run starts; its steps get keys of their own.
pub fn new_workflow(interface: &mut Interface) {
    interface.agents.workflow_runs += 1;
}

/// A workflow step's news, for the step at `index` of the run going on now.
pub fn step(interface: &mut Interface, index: usize, name: &str, news: StepNews) {
    let agents = &mut interface.agents;
    let key = step_key(agents.workflow_runs, index);
    match news {
        StepNews::Started(stop) => {
            agents.entries.retain(|entry| entry.key != key);
            agents
                .entries
                .push(Entry::new(key, name.to_owned(), Some(stop), None));
        }
        StepNews::Event(event) => {
            let (price, painter) = (interface.meter.price, interface.painter);
            if let AgentEvent::Stream(StreamEvent::Usage(usage)) = event {
                let model = interface.model.name.clone();
                interface
                    .spending
                    .record(&model, Kind::Workflow, usage, price);
            }
            if let Some(entry) = interface.agents.entry_mut(&key) {
                apply(entry, &event, price, painter);
            }
        }
        StepNews::Finished(answered) => {
            let stopped = agents
                .entry(&key)
                .and_then(|entry| entry.stop.as_ref())
                .is_some_and(Stopper::is_stopped);
            let state = match (answered, stopped) {
                (true, _) => State::Done,
                (false, true) => State::Stopped,
                (false, false) => State::Failed,
            };
            end(interface, &key, state);
        }
    }
}

fn step_key(run: usize, index: usize) -> Key {
    Key::Step { run, index }
}

/// Marks the agent ended and returns the dim line main's transcript gets for it.
fn end(interface: &mut Interface, key: &Key, state: State) -> Option<String> {
    let painter = interface.painter;
    let entry = interface.agents.entry_mut(key)?;
    flush(entry);
    entry.state = state;
    entry.ended = Some(Instant::now());
    entry.doing.clear();
    let (mark, word, color) = match state {
        State::Done => ("✓", "finished", Color::Leaf),
        State::Stopped => ("◼", "stopped", Color::Amber),
        _ => ("✗", "failed", Color::Rose),
    };
    let tokens = render::thousands(entry.usage.input + entry.usage.cache_read + entry.usage.output);
    let text = format!(
        "{} {word} · {} · {tokens} tokens",
        entry.name,
        duration(entry.elapsed().as_secs())
    );
    Some(format!(
        "  {} {}",
        painter.paint(color, mark),
        painter.paint(Color::Dim, &text)
    ))
}

/// One event of an agent: its tokens, what it does now and its transcript.
pub(super) fn apply(
    entry: &mut Entry,
    event: &AgentEvent,
    price: Option<crate::pricing::Price>,
    painter: crate::style::Painter,
) {
    if entry.state == State::Waiting && !matches!(event, AgentEvent::Approval { .. }) {
        entry.state = State::Running;
    }
    match event {
        AgentEvent::Stream(StreamEvent::Usage(usage)) => {
            entry.usage.add(*usage);
            entry.spend.add(usage, price);
        }
        AgentEvent::Stream(StreamEvent::TextDelta(text)) => {
            entry.doing = "Writing the answer".into();
            entry.partial.push_str(text);
            while let Some(position) = entry.partial.find('\n') {
                let line: String = entry.partial.drain(..=position).collect();
                push_line(entry, format!("  {}", line.trim_end()));
            }
        }
        AgentEvent::Stream(StreamEvent::ThinkingDelta(_)) => entry.doing = "Thinking".into(),
        AgentEvent::ToolStart { name, summary, .. } => {
            flush(entry);
            entry.doing = doing(name, summary);
            push_line(entry, render::tool_line(painter, name, summary));
        }
        AgentEvent::Approval { .. } => {
            entry.state = State::Waiting;
            entry.doing = "Waiting for approval".into();
        }
        AgentEvent::Notice(text) => push_line(entry, render::notice_line(painter, text)),
        _ => {}
    }
}

/// The answer's unfinished line goes into the transcript.
fn flush(entry: &mut Entry) {
    let rest = std::mem::take(&mut entry.partial);
    if !rest.trim().is_empty() {
        push_line(entry, format!("  {}", rest.trim_end()));
    }
}

fn push_line(entry: &mut Entry, line: String) {
    entry.lines.push(line);
    let extra = entry.lines.len().saturating_sub(MOST_LINES);
    entry.lines.drain(..extra);
}

/// A call as a short line of what the agent does: `Reading src/main.rs`.
pub fn doing(name: &str, summary: &str) -> String {
    let verb = match name {
        "read" => "Reading",
        "bash" => "Running",
        "grep" => "Searching for",
        "glob" => "Finding",
        "edit" => "Editing",
        "write" => "Writing",
        "web_fetch" => "Fetching",
        "web_search" => "Searching the web for",
        _ => return format!("{name} {summary}").trim().to_owned(),
    };
    format!("{verb} {summary}").trim().to_owned()
}
