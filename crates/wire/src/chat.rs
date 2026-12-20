//! `OpenAI` Chat Completions: request body and streamed chunk decoding.

use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::{BlobRef, ContentBlock, Message, Role, StopReason, StreamEvent, ToolSpec, Usage};

pub struct ChatRequest<'a> {
    pub model: &'a str,
    pub system: &'a str,
    pub messages: &'a [Message],
    pub tools: &'a [ToolSpec],
    pub max_tokens: Option<u32>,
    /// Where image files are kept; images are sent inline as data URLs.
    pub blobs: &'a Path,
}

pub fn request_body(request: &ChatRequest) -> Value {
    let mut messages = vec![json!({"role": "system", "content": request.system})];
    for message in request.messages {
        messages.extend(wire_messages(message, request.blobs));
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

/// One internal message can become several wire messages: tool results go output as `role: tool`.
fn wire_messages(message: &Message, blobs: &Path) -> Vec<Value> {
    let mut text = String::new();
    let mut images = Vec::new();
    let mut tool_calls = Vec::new();
    let mut results = Vec::new();
    for block in &message.content {
        match block {
            ContentBlock::Text { text: part } => text.push_str(part),
            ContentBlock::Image { media_type, data } => match image_url(blobs, media_type, data) {
                Some(url) => images.push(json!({"type": "image_url", "image_url": {"url": url}})),
                None => text.push_str("[an image that is no longer on disk]"),
            },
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
            } => results.push(json!({
                "role": "tool", "tool_call_id": call_id, "content": plain_text(content),
            })),
        }
    }
    let role = match message.role {
        Role::User => "user",
        Role::Assistant => "assistant",
    };
    let mut output = results;
    if !images.is_empty() {
        let mut parts = vec![json!({"type": "text", "text": text})];
        parts.extend(images);
        output.push(json!({"role": role, "content": parts}));
    } else if !text.is_empty() || !tool_calls.is_empty() {
        let mut wire = json!({"role": role, "content": text});
        if !tool_calls.is_empty() {
            wire["tool_calls"] = Value::Array(tool_calls);
        }
        output.push(wire);
    }
    output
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

/// Turns streamed chunks into events. Tool calls are keyed by `index` on the wire.
#[derive(Default)]
pub struct ChunkDecoder {
    open_calls: Vec<(u64, String)>,
    stop: Option<StopReason>,
}

impl ChunkDecoder {
    pub fn decode(&mut self, chunk: &Value) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        if let Some(usage) = chunk.get("usage").filter(|usage| usage.is_object()) {
            events.push(StreamEvent::Usage(usage_from(usage)));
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
            events.push(StreamEvent::TextDelta(text.to_owned()));
        }
        for call in delta["tool_calls"].as_array().into_iter().flatten() {
            self.tool_call_delta(call, &mut events);
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            self.stop = Some(stop_reason(reason));
        }
        events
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
        let mut events: Vec<_> = self
            .open_calls
            .drain(..)
            .map(|(_, id)| StreamEvent::ToolCallEnd { id })
            .collect();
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

fn usage_from(usage: &Value) -> Usage {
    let prompt = usage["prompt_tokens"].as_u64().unwrap_or(0);
    let cached = usage["prompt_tokens_details"]["cached_tokens"]
        .as_u64()
        .unwrap_or(0);
    Usage {
        input: prompt.saturating_sub(cached),
        output: usage["completion_tokens"].as_u64().unwrap_or(0),
        cache_read: cached,
        cache_write: 0,
    }
}

#[cfg(test)]
mod tests;
