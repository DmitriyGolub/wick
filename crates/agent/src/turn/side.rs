//! `/btw`: one question about the conversation, answered from what is in it, without tools,
//! and kept out of it. The request starts with the same prefix as the conversation's, so a
//! server's prompt cache serves it.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::Value;
use wick_wire::{Client, Endpoint, Message, StopReason, Usage, WireError};

use super::{Agent, Host, ToolReply, draft};
use crate::bus::{AgentEvent, Answer};

const SIDE_NOTE: &str = "[wick: a side question from the user. Answer it in a few sentences from \
what this conversation already holds, without calling tools. It is not a new task: do not start \
or change any work.]";

/// A request that is ready to send on any thread.
pub struct SideQuestion {
    client: Client,
    endpoint: Endpoint,
    body: Value,
    cancel: Arc<AtomicBool>,
    repeated_lines: usize,
}

impl Agent {
    /// The side question as a request over the conversation so far; `cancel` stops it.
    pub fn side_question(&self, question: &str, cancel: Arc<AtomicBool>) -> SideQuestion {
        let mut messages = self.history.clone();
        messages.push(Message::user_text(format!("{SIDE_NOTE}\n\n{question}")));
        SideQuestion {
            client: self.client.clone(),
            endpoint: self.target.endpoint.clone(),
            body: self.request(&messages, &self.tools),
            cancel,
            repeated_lines: self.loops.repeated_lines,
        }
    }
}

impl Agent {
    /// Keeps a prompt and its answer that came from outside a turn, such as a workflow's.
    pub fn add_exchange(&mut self, prompt: &str, answer: &str) {
        self.remember(Message::user_text(prompt), None);
        let reply = Message {
            role: wick_wire::Role::Assistant,
            content: vec![wick_wire::ContentBlock::Text {
                text: answer.to_owned(),
            }],
        };
        self.remember(reply, None);
    }
}

impl SideQuestion {
    /// The answer's text and what the request used.
    pub fn ask(self) -> Result<(String, Usage), WireError> {
        let events = self
            .client
            .stream_chat(&self.endpoint, self.body, Arc::clone(&self.cancel));
        let draft = draft::collect(&events, &mut Quiet, &self.cancel, None, self.repeated_lines)?;
        if draft.stop == StopReason::Cancelled {
            return Err(WireError::Permanent {
                message: "the side question was stopped".into(),
                hint: String::new(),
            });
        }
        Ok((draft.text.trim().to_owned(), draft.usage))
    }
}

/// A host for a request whose tool calls are never run.
struct Quiet;

impl Host for Quiet {
    fn event(&mut self, _event: AgentEvent) {}

    fn approve(&mut self, _tool: &str, _arguments: &Value, _summary: &str) -> Answer {
        Answer::No {
            reason: "no tools for a side question".into(),
        }
    }

    fn run_tool(&mut self, _name: &str, _arguments: &Value) -> ToolReply {
        ToolReply::text("no tools for a side question", true)
    }
}
