use std::sync::mpsc::Receiver;

use wick_wire::{ContentBlock, Message, Role, StopReason, StreamEvent, Usage, WireError};

use super::Host;
use crate::bus::AgentEvent;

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
}

impl Draft {
    pub fn cancelled() -> Self {
        Self {
            stop: StopReason::Cancelled,
            ..Self::default()
        }
    }

    pub fn into_message(self) -> Message {
        let mut content = Vec::new();
        if !self.thinking.is_empty() {
            content.push(ContentBlock::Thinking {
                text: self.thinking,
                signature: None,
            });
        }
        if !self.text.is_empty() {
            content.push(ContentBlock::Text { text: self.text });
        }
        for call in self.calls {
            let arguments = serde_json::from_str(&call.arguments)
                .unwrap_or(serde_json::Value::String(call.arguments));
            content.push(ContentBlock::ToolCall {
                id: call.id,
                name: call.name,
                arguments,
            });
        }
        Message {
            role: Role::Assistant,
            content,
        }
    }
}

pub fn collect(events: &Receiver<StreamEvent>, host: &mut dyn Host) -> Result<Draft, WireError> {
    let mut draft = Draft::default();
    for event in events {
        match &event {
            StreamEvent::TextDelta(text) => draft.text.push_str(text),
            StreamEvent::ThinkingDelta(text) => draft.thinking.push_str(text),
            StreamEvent::ToolCallStart { id, name } => draft.calls.push(PendingCall {
                id: id.clone(),
                name: name.clone(),
                arguments: String::new(),
            }),
            StreamEvent::ToolCallDelta { id, arguments } => {
                if let Some(call) = draft.calls.iter_mut().find(|call| call.id == *id) {
                    call.arguments.push_str(arguments);
                }
            }
            StreamEvent::ToolCallEnd { .. } => {}
            StreamEvent::Usage(usage) => draft.usage.add(*usage),
            StreamEvent::Done { stop } => draft.stop = *stop,
            StreamEvent::Error(error) => return Err(error.clone()),
        }
        host.event(AgentEvent::Stream(event));
    }
    Ok(draft)
}
