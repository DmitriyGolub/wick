//! `OpenAI` Chat Completions: request body and streamed chunk decoding.

mod cache;
mod decode;
mod usage;

use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::{BlobRef, ContentBlock, Effort, Message, ReasoningField, Role, ToolSpec};

pub use cache::takes_cache_key;
pub(crate) use decode::ChunkDecoder;

pub struct ChatRequest<'a> {
    pub model: &'a str,
    pub system: &'a str,
    pub messages: &'a [Message],
    pub tools: &'a [ToolSpec],
    pub max_tokens: Option<u32>,
    /// Where pasted images are, to send them inline as data URLs; `None` for a model that does
    /// not take images, which then gets a note in their place, as Codex does.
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
    /// `prompt_cache_key`: one value per conversation, so `OpenAI` routes its requests to the
    /// machine that holds their prefix. Only for hosts that [`takes_cache_key`].
    pub cache_key: Option<&'a str>,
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
    if let Some(key) = request.cache_key {
        body["prompt_cache_key"] = json!(key);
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

/// One internal message can become several wire messages: tool results go out as `role: tool`.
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

#[cfg(test)]
mod tests;
