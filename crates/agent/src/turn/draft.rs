use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use wick_wire::{ContentBlock, Message, Role, StopReason, StreamEvent, Usage, WireError};

use super::Host;
use super::loops::RepeatedLines;
use super::parallel::Speculation;
use crate::bus::AgentEvent;

const CANCEL_CHECK: Duration = Duration::from_millis(50);

#[derive(Debug, Clone)]
pub struct PendingCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

/// One assistant reply being assembled from stream events.
#[derive(Debug, Default)]
pub struct Draft {
    pub text: String,
    pub thinking: String,
    pub calls: Vec<PendingCall>,
    pub usage: Usage,
    pub stop: StopReason,
    /// The line the reply kept saying; the reply was cut there.
    pub repeating: Option<String>,
}

impl Draft {
    pub fn cancelled() -> Self {
        Self {
            stop: StopReason::Cancelled,
            ..Self::default()
        }
    }

    /// The reply as it goes into the history: thinking, text, then the calls.
    pub fn message(&self) -> Message {
        let mut content = Vec::new();
        if !self.thinking.is_empty() {
            content.push(ContentBlock::Thinking {
                text: self.thinking.clone(),
                signature: None,
            });
        }
        if !self.text.is_empty() {
            content.push(ContentBlock::Text {
                text: self.text.clone(),
            });
        }
        for call in &self.calls {
            let arguments = serde_json::from_str(&call.arguments)
                .unwrap_or_else(|_| serde_json::Value::String(call.arguments.clone()));
            content.push(ContentBlock::ToolCall {
                id: call.id.clone(),
                name: call.name.clone(),
                arguments,
            });
        }
        Message {
            role: Role::Assistant,
            content,
        }
    }
}

/// Gathers one reply. Stopping does not wait for the server: while it is still reading the
/// prompt nothing arrives, so `cancel` is checked between short waits. Calls cut off by a stop
/// are dropped, since they would have no results. A reply that says one line `repeated_lines`
/// times is cut there: dropping `events` ends the request.
pub fn collect(
    events: &Receiver<StreamEvent>,
    host: &mut dyn Host,
    cancel: &AtomicBool,
    mut early: Option<&mut Speculation>,
    repeated_lines: usize,
) -> Result<Draft, WireError> {
    let mut draft = Draft::default();
    let mut lines = RepeatedLines::new(repeated_lines);
    loop {
        if draft.repeating.is_some() {
            draft.calls.clear();
            break;
        }
        if cancel.load(Ordering::Relaxed) {
            draft.stop = StopReason::Cancelled;
            break;
        }
        let event = match events.recv_timeout(CANCEL_CHECK) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match &event {
            StreamEvent::TextDelta(text) => {
                draft.text.push_str(text);
                draft.repeating = lines.feed(text);
            }
            StreamEvent::ThinkingDelta(text) => {
                draft.thinking.push_str(text);
                draft.repeating = lines.feed(text);
            }
            StreamEvent::ToolCallStart { id, name } => draft.calls.push(PendingCall {
                id: id.clone(),
                name: name.clone(),
                arguments: String::new(),
            }),
            StreamEvent::ToolCallDelta { id, arguments } => {
                if let Some(call) = draft.calls.iter_mut().find(|call| call.id == *id) {
                    call.arguments.push_str(arguments);
                    if let Some(early) = early.as_deref_mut() {
                        early.offer(call);
                    }
                }
            }
            StreamEvent::ToolCallEnd { .. } => {}
            StreamEvent::Usage(usage) => draft.usage.add(*usage),
            StreamEvent::Done { stop } => draft.stop = *stop,
            StreamEvent::Error(error) => return Err(error.clone()),
        }
        host.event(AgentEvent::Stream(event));
    }
    if draft.stop == StopReason::Cancelled {
        draft.calls.clear();
    }
    Ok(draft)
}
