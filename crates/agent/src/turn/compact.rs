//! `/compact`: the model writes a summary of the conversation, and the summary replaces it.

use serde_json::Value;
use wick_wire::{ContentBlock, Message, Role, StopReason, WireError};

use super::{Agent, Host, ToolReply};
use crate::bus::{AgentEvent, Answer};

const ASK_FOR_SUMMARY: &str = "Write a handoff summary of this conversation so that you can continue the work from it alone. Use these sections, each short and concrete, and leave out a section with nothing in it:\n\n## Goal\nWhat the user wants, in their words where it matters.\n## Constraints\nRules, preferences and limits the user set.\n## Done\nWhat was finished, with files changed and what changed in them.\n## In progress\nWhat was being done when the summary was asked for.\n## Decisions\nChoices made and why.\n## Next steps\nWhat to do next, in order.\n## Files\nPaths that matter, one line each on why.\n\nNo greeting and no closing remarks.";
/// The first line of the message that replaces a compacted conversation.
pub const SUMMARY_HEADER: &str = "Summary of the conversation so far:";
/// The assistant reply that follows the summary.
pub const CONTINUE: &str = "Understood. I will continue from this summary.";
pub(super) const CHARACTERS_PER_TOKEN: usize = 4;
const MASK_SMALLEST_CHARS: usize = 400;
const MASKED_PREFIX: &str = "[output cleared to save context:";
/// What stands in for a long argument of an old call, such as the content of a `write`.
const CLEARED_ARGUMENT: &str = "[cleared to save context; read the file to see what is there now]";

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
        ToolReply::text("no tools while summarizing", true)
    }
}

impl Agent {
    /// Replaces older history with a summary the model writes and keeps the newest turns, up to
    /// `keep_tokens`, word for word. The history stays as it was when the request fails or is
    /// cancelled.
    pub fn compact(&mut self, keep_tokens: u64) -> Result<Compaction, WireError> {
        self.cancel
            .store(false, std::sync::atomic::Ordering::Relaxed);
        let before = estimate(&self.history);
        let cut = cut_point(&self.history, keep_tokens);
        let mut request = self.history[..cut].to_vec();
        request.push(Message::user_text(ASK_FOR_SUMMARY));
        let body = self.request(&request, &self.tools);
        self.cache
            .expect("a summary of the older turns was asked for");
        let draft = self.send_checked(&mut Silent, &body, None)?;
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
        let mut kept = vec![
            Message::user_text(format!("{SUMMARY_HEADER}\n\n{summary}")),
            Message {
                role: Role::Assistant,
                content: vec![ContentBlock::Text {
                    text: CONTINUE.into(),
                }],
            },
        ];
        kept.extend_from_slice(&self.history[cut..]);
        if let Some(session) = &mut self.session {
            let _ = session.compaction(&kept, before);
        }
        self.history = kept;
        self.budget.forget();
        self.cache.expect("the conversation was summarized");
        self.start_session("compact");
        Ok(Compaction {
            before,
            after: estimate(&self.history),
        })
    }
}

/// How much `mask_old_outputs` cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Masked {
    pub outputs: usize,
    pub tokens: u64,
}

impl Agent {
    /// Replaces old tool outputs with a short note that says how to get them again: the files
    /// and commands are still there, so nothing is lost for good. The last two prompts and
    /// whatever fits in `protect_tokens` stay whole. Clearing changes the cached prompt prefix,
    /// so it happens only when at least `minimum_tokens` come free.
    pub fn mask_old_outputs(&mut self, protect_tokens: u64, minimum_tokens: u64) -> Masked {
        let boundary = protected_from(&self.history, protect_tokens);
        self.mask_outputs_before(boundary, minimum_tokens)
    }

    /// Clears outputs older than the newest `protect_tokens`, the current turn included, for
    /// a turn that alone grew past the limit.
    pub(super) fn mask_all_but(&mut self, protect_tokens: u64) -> Masked {
        let boundary = fits_from(&self.history, protect_tokens);
        self.mask_outputs_before(boundary, 1)
    }

    fn mask_outputs_before(&mut self, boundary: usize, minimum_tokens: u64) -> Masked {
        let calls = call_summaries(&self.history[..boundary]);
        let mut masked = Masked::default();
        let mut cleared = self.history.clone();
        for message in &mut cleared[..boundary] {
            for block in &mut message.content {
                if let ContentBlock::ToolCall { arguments, .. } = block {
                    let size = clear_long_arguments(arguments);
                    if size > 0 {
                        masked.outputs += 1;
                        masked.tokens += (size / CHARACTERS_PER_TOKEN) as u64;
                    }
                    continue;
                }
                let ContentBlock::ToolResult {
                    call_id, content, ..
                } = block
                else {
                    continue;
                };
                let size: usize = content.iter().map(text_length).sum();
                let call = calls.get(call_id.as_str()).cloned().unwrap_or_default();
                if size < MASK_SMALLEST_CHARS || is_masked(content) || is_skill(&call) {
                    continue;
                }
                *content = vec![ContentBlock::Text {
                    text: format!("{MASKED_PREFIX} {call}; call the tool again to see it]"),
                }];
                masked.outputs += 1;
                masked.tokens += (size / CHARACTERS_PER_TOKEN) as u64;
            }
        }
        if masked.tokens < minimum_tokens {
            return Masked::default();
        }
        self.history = cleared;
        self.budget.forget();
        self.cache.expect("old tool outputs were cleared");
        masked
    }
}

/// The start of what stays whole: the second newest prompt, or earlier if more fits.
fn protected_from(history: &[Message], protect_tokens: u64) -> usize {
    let prompts: Vec<usize> = (0..history.len())
        .filter(|index| is_prompt(&history[*index]))
        .collect();
    let last_two = prompts.iter().rev().nth(1).copied().unwrap_or(0);
    last_two.min(fits_from(history, protect_tokens))
}

/// The oldest message from which the rest fits in `protect_tokens`.
fn fits_from(history: &[Message], protect_tokens: u64) -> usize {
    (0..history.len())
        .find(|index| estimate(&history[*index..]) <= protect_tokens)
        .unwrap_or(history.len())
}

fn call_summaries(history: &[Message]) -> std::collections::HashMap<&str, String> {
    history
        .iter()
        .flat_map(|message| &message.content)
        .filter_map(|block| match block {
            ContentBlock::ToolCall {
                id,
                name,
                arguments,
            } => Some((
                id.as_str(),
                format!("{name} {}", super::summary::summary(name, arguments)),
            )),
            _ => None,
        })
        .collect()
}

/// Replaces the long string arguments of a call, such as a whole file given to `write` or the
/// texts of an `edit`, with a short note; the characters cleared.
fn clear_long_arguments(arguments: &mut Value) -> usize {
    let Some(fields) = arguments.as_object_mut() else {
        return 0;
    };
    let mut cleared = 0;
    for value in fields.values_mut() {
        if let Some(text) = value.as_str()
            && text.len() >= MASK_SMALLEST_CHARS
        {
            cleared += text.len() - CLEARED_ARGUMENT.len();
            *value = Value::String(CLEARED_ARGUMENT.into());
        }
    }
    cleared
}

/// Loaded skills are lasting instructions, as the Agent Skills guide asks; they are not cleared.
fn is_skill(call: &str) -> bool {
    call.starts_with("skill ")
}

fn text_length(block: &ContentBlock) -> usize {
    match block {
        ContentBlock::Text { text } => text.len(),
        _ => 0,
    }
}

fn is_masked(content: &[ContentBlock]) -> bool {
    matches!(content.first(), Some(ContentBlock::Text { text }) if text.starts_with(MASKED_PREFIX))
}

/// Where the summarized part ends: the start of the oldest prompt whose turns, to the end, fit
/// in `keep_tokens`. Cutting at a prompt keeps every call with its result. With no such prompt
/// past the first message, everything is summarized.
pub(super) fn cut_point(history: &[Message], keep_tokens: u64) -> usize {
    let mut cut = history.len();
    for index in (1..history.len()).rev() {
        if estimate(&history[index..]) > keep_tokens {
            break;
        }
        if is_prompt(&history[index]) {
            cut = index;
        }
    }
    cut
}

pub(super) fn is_prompt(message: &Message) -> bool {
    message.role == Role::User
        && message.content.iter().any(|block| {
            matches!(block, ContentBlock::Text { text } if !crate::permissions::is_wick_note(text))
        })
}

/// A rough token count of messages: their JSON size divided by four.
pub(crate) fn estimate(messages: &[Message]) -> u64 {
    let characters: usize = messages
        .iter()
        .map(|message| serde_json::to_string(message).map_or(0, |text| text.len()))
        .sum();
    u64::try_from(characters / CHARACTERS_PER_TOKEN).unwrap_or(u64::MAX)
}
