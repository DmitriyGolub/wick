//! `OpenAI` Chat Completions: request body and streamed chunk decoding.

mod cache;
mod usage;

use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::{
    BlobRef, ContentBlock, Effort, Message, ReasoningField, Role, StopReason, StreamEvent, ToolSpec,
};
use usage::usage_from;

pub struct ChatRequest<'a> {
    pub model: &'a str,
    pub system: &'a str,
    pub messages: &'a [Message],
    pub tools: &'a [ToolSpec],
    pub max_tokens: Option<u32>,
    /// Where image files are kept; images are sent inline as data URLs.
    /// Where pasted images are; `None` for a model that does not take images, which then gets
    /// a note in their place, as Codex does.
    pub blobs: Option<&'a Path>,
    /// Mark the system prompt and the newest message with `cache_control`, for Anthropic models
    /// behind `OpenRouter` and other proxies; other servers cache on their own.
    pub cache_breakpoints: bool,
    /// The effort and where this server reads it; `None` leaves the server's default.
    pub effort: Option<(Effort, ReasoningField)>,
    /// Send each assistant message's thinking back as `reasoning_content`. Local chat
    /// templates such as Qwen's put it back into the prompt for the turn in progress; without
    /// it they write an empty think block where the model wrote its thinking, and the server
    /// reads everything after that again.
    pub replay_reasoning: bool,
}

pub fn request_body(request: &ChatRequest) -> Value {
    let mut messages = vec![json!({"role": "system", "content": request.system})];
    for message in request.messages {
        messages.extend(wire_messages(
            message,
            request.blobs,
            request.replay_reasoning,
        ));
    }
    if request.cache_breakpoints {
        cache::mark_breakpoints(&mut messages);
    }
    let mut body = json!({
        "model": request.model,
        "messages": messages,
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    if !request.tools.is_empty() {
        body["tools"] = request.tools.iter().map(tool_json).collect();
    }
    if let Some(max_tokens) = request.max_tokens {
        body["max_tokens"] = json!(max_tokens);
    }
    if let Some((effort, field)) = request.effort {
        crate::reasoning::apply(&mut body, effort, field);
    }
    body
}

fn tool_json(tool: &ToolSpec) -> Value {
    json!({"type": "function", "function": {
        "name": tool.name, "description": tool.description, "parameters": tool.parameters,
    }})
}

fn image_url(blobs: &Path, media_type: &str, data: &BlobRef) -> Option<String> {
    let bytes = std::fs::read(blobs.join(&data.0)).ok()?;
    Some(format!(
        "data:{media_type};base64,{}",
        STANDARD.encode(bytes)
    ))
}

fn image_part(
    blobs: Option<&Path>,
    media_type: &str,
    data: &BlobRef,
) -> Result<Value, &'static str> {
    let blobs = blobs.ok_or("[an image was here; this model does not take images]")?;
    let url = image_url(blobs, media_type, data).ok_or("[an image that is no longer on disk]")?;
    Ok(json!({"type": "image_url", "image_url": {"url": url}}))
}

/// One internal message can become several wire messages: tool results go output as `role: tool`.
fn wire_messages(message: &Message, blobs: Option<&Path>, replay_reasoning: bool) -> Vec<Value> {
    let mut text = String::new();
    let mut reasoning = String::new();
    let mut images = Vec::new();
    let mut tool_calls = Vec::new();
    let mut results = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text: part } => {
                if !text.is_empty() {
                    text.push_str("\n\n");
                }
                text.push_str(part);
            }
            ContentBlock::Image { media_type, data } => match image_part(blobs, media_type, data) {
                Ok(part) => images.push(part),
                Err(note) => text.push_str(note),
            },
            ContentBlock::Thinking { text: part, .. } if replay_reasoning => {
                reasoning.push_str(part);
            }
            ContentBlock::Thinking { .. } => {}
            ContentBlock::ToolCall {
                id,
                name,
                arguments,
            } => tool_calls.push(json!({
                "id": id, "type": "function",
                "function": {"name": name, "arguments": arguments.to_string()},
            })),
            ContentBlock::ToolResult {
                call_id, content, ..
            } => results.push(tool_message(call_id, content, blobs, &mut images)),
        }
    }
    let role = match message.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    let mut output = results;
    if !images.is_empty() {
        if text.is_empty() {
            text.push_str("[images the tools returned]");
        }
        let mut parts = vec![json!({"type": "text", "text": text})];
        parts.extend(images);
        output.push(json!({"role": role, "content": parts}));
    } else if !text.is_empty() || !tool_calls.is_empty() || !reasoning.is_empty() {
        let mut wire = json!({"role": role, "content": text});
        if !reasoning.is_empty() {
            wire["reasoning_content"] = json!(reasoning);
        }
        if !tool_calls.is_empty() {
            wire["tool_calls"] = Value::Array(tool_calls);
        }
        output.push(wire);
    }
    output
}

/// A tool result as a `role: tool` message; its images are moved to `images`, because the wire
/// takes images only in user messages.
fn tool_message(
    call_id: &str,
    content: &[ContentBlock],
    blobs: Option<&Path>,
    images: &mut Vec<Value>,
) -> Value {
    let mut text = plain_text(content);
    for block in content {
        if let ContentBlock::Image { media_type, data } = block {
            text.push('\n');
            match image_part(blobs, media_type, data) {
                Ok(part) => {
                    images.push(part);
                    text.push_str("[the image follows in the next message]");
                }
                Err(note) => text.push_str(note),
            }
        }
    }
    json!({"role": "tool", "tool_call_id": call_id, "content": text})
}

fn plain_text(content: &[ContentBlock]) -> String {
    content
        .iter()
        .filter_map(|block| match block {
            ContentBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

const THINK_START: &str = "<think>";
const THINK_END: &str = "</think>";

/// Turns streamed chunks into events. Tool calls are keyed by `index` on the wire.
#[derive(Default)]
pub(crate) struct ChunkDecoder {
    open_calls: Vec<(u64, String)>,
    stop: Option<StopReason>,
    in_think: bool,
    held: String,
}

impl ChunkDecoder {
    pub fn decode(&mut self, chunk: &Value) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        let usage = chunk.get("usage").filter(|usage| usage.is_object());
        let timings = chunk.get("timings").filter(|timings| timings.is_object());
        if usage.is_some() || timings.is_some() {
            events.push(StreamEvent::Usage(usage::with_timings(
                usage_from(usage.unwrap_or(&Value::Null)),
                timings.unwrap_or(&Value::Null),
            )));
        }
        if let Some(error) = chunk.get("error").filter(|error| !error.is_null()) {
            events.push(StreamEvent::Error(crate::errors::stream_error(error)));
            return events;
        }
        let Some(choice) = chunk["choices"].get(0) else {
            return events;
        };
        let delta = &choice["delta"];
        for key in ["reasoning_content", "reasoning"] {
            if let Some(text) = delta[key].as_str().filter(|text| !text.is_empty()) {
                events.push(StreamEvent::ThinkingDelta(text.to_owned()));
            }
        }
        if let Some(text) = delta["content"].as_str().filter(|text| !text.is_empty()) {
            self.content(text, &mut events);
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            self.tool_call_delta(call, &mut events);
        }
        match choice["finish_reason"].as_str() {
            Some("error") => events.push(StreamEvent::Error(crate::errors::stream_error(
                &Value::Null,
            ))),
            Some(reason) => self.stop = Some(stop_reason(reason)),
            None => {}
        }
        events
    }

    /// Whether a chunk said why the reply ended.
    pub fn has_finish_reason(&self) -> bool {
        self.stop.is_some()
    }

    /// Text in `content`, where servers that leave reasoning unparsed (llama.cpp with
    /// `--reasoning-format none`, some Ollama models) put it between `<think>` tags. A tag cut
    /// between two chunks waits for the next one.
    fn content(&mut self, text: &str, events: &mut Vec<StreamEvent>) {
        let mut rest = std::mem::take(&mut self.held) + text;
        loop {
            let tag = if self.in_think {
                THINK_END
            } else {
                THINK_START
            };
            if let Some(at) = rest.find(tag) {
                self.emit(&rest[..at], events);
                rest.drain(..at + tag.len());
                self.in_think = !self.in_think;
                continue;
            }
            let keep = (1..tag.len())
                .rev()
                .find(|size| rest.ends_with(&tag[..*size]))
                .unwrap_or(0);
            let split = rest.len() - keep;
            self.emit(&rest[..split], events);
            rest[split..].clone_into(&mut self.held);
            return;
        }
    }

    fn emit(&self, text: &str, events: &mut Vec<StreamEvent>) {
        if text.is_empty() {
            return;
        }
        events.push(if self.in_think {
            StreamEvent::ThinkingDelta(text.to_owned())
        } else {
            StreamEvent::TextDelta(text.to_owned())
        });
    }

    fn tool_call_delta(&mut self, call: &Value, events: &mut Vec<StreamEvent>) {
        let index = call["index"].as_u64().unwrap_or(0);
        let known = self.open_calls.iter().find(|(open, _)| *open == index);
        let id = if let Some((_, id)) = known {
            id.clone()
        } else {
            let id = call["id"]
                .as_str()
                .map_or_else(|| format!("call_{index}"), str::to_owned);
            let name = call["function"]["name"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            self.open_calls.push((index, id.clone()));
            events.push(StreamEvent::ToolCallStart {
                id: id.clone(),
                name,
            });
            id
        };
        if let Some(arguments) = call["function"]["arguments"]
            .as_str()
            .filter(|arguments| !arguments.is_empty())
        {
            events.push(StreamEvent::ToolCallDelta {
                id,
                arguments: arguments.to_owned(),
            });
        }
    }

    /// Closes open tool calls and reports why the model stopped.
    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        let held = std::mem::take(&mut self.held);
        self.emit(&held, &mut events);
        events.extend(
            self.open_calls
                .drain(..)
                .map(|(_, id)| StreamEvent::ToolCallEnd { id }),
        );
        let stop = self.stop.take().unwrap_or(StopReason::EndTurn);
        events.push(StreamEvent::Done { stop });
        events
    }
}

fn stop_reason(reason: &str) -> StopReason {
    match reason {
        "tool_calls" | "function_call" => StopReason::ToolUse,
        "length" => StopReason::MaxTokens,
        _ => StopReason::EndTurn,
    }
}

#[cfg(test)]
mod tests;
