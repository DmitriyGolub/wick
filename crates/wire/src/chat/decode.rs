//! Streamed Chat Completions chunks turned into events.

use serde_json::Value;

use super::usage::{self, usage_from};
use crate::{StopReason, StreamEvent};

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
