//! `/compact`: the model writes a summary of the conversation, and the summary replaces it.

use serde_json::Value;
use wick_wire::{Message, Role, StopReason, WireError};

use super::{Agent, Host, ToolReply};
use crate::bus::{AgentEvent, Answer};

const ASK_FOR_SUMMARY: &str = "Write a summary of this conversation so that you can continue the work from it alone. Keep: the user's goal and requests, decisions made, files read or changed with what changed, commands run and their results, what is done, what is left, and anything the user asked to remember. Be concise and concrete; no greeting.";
/// The first line of the message that replaces a compacted conversation.
pub const SUMMARY_HEADER: &str = "Summary of the conversation so far:";
/// The assistant reply that follows the summary.
pub const CONTINUE: &str = "Understood. I will continue from this summary.";
const CHARACTERS_PER_TOKEN: usize = 4;

/// The conversation size before and after, in estimated tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Compaction {
    pub before: u64,
    pub after: u64,
}

struct Silent;

impl Host for Silent {
    fn event(&mut self, _event: AgentEvent) {}

    fn approve(&mut self, _tool: &str, _arguments: &Value, _summary: &str) -> Answer {
        Answer::No {
            reason: "no tools while summarizing".into(),
        }
    }

    fn run_tool(&mut self, _name: &str, _arguments: &Value) -> ToolReply {
        ToolReply {
            text: "no tools while summarizing".into(),
            is_error: true,
        }
    }
}

impl Agent {
    /// Replaces the history with a summary the model writes. The history stays as it was when
    /// the request fails or is cancelled.
    pub fn compact(&mut self) -> Result<Compaction, WireError> {
        self.cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let before = estimate(&self.history);
        let mut request = self.history.clone();
        request.push(Message::user_text(ASK_FOR_SUMMARY));
        let draft = self.stream_with_retries(&mut Silent, &request, &[])?;
        self.usage.add(draft.usage);
        if draft.stop == StopReason::Cancelled {
            return Err(WireError::Permanent {
                message: "summary stopped".into(),
                hint: "the conversation is unchanged".into(),
            });
        }
        let summary = draft.text.trim();
        if summary.is_empty() {
            return Err(WireError::Permanent {
                message: "the model returned an empty summary".into(),
                hint: "try again or use /new".into(),
            });
        }
        let kept = vec![
            Message::user_text(format!("{SUMMARY_HEADER}\n\n{summary}")),
            Message {
                role: Role::Assistant,
                content: vec![wick_wire::ContentBlock::Text {
                    text: CONTINUE.into(),
                }],
            },
        ];
        if let Some(session) = &mut self.session {
            let _ = session.compaction(&kept, before);
        }
        self.history = kept;
        Ok(Compaction {
            before,
            after: estimate(&self.history),
        })
    }
}

/// A rough token count of messages: their JSON size divided by four.
pub fn estimate(messages: &[Message]) -> u64 {
    let characters: usize = messages
        .iter()
        .map(|message| serde_json::to_string(message).map_or(0, |text| text.len()))
        .sum();
    u64::try_from(characters / CHARACTERS_PER_TOKEN).unwrap_or(u64::MAX)
}
