//! Prompt cache breakpoints in the Anthropic shape, which `OpenRouter` and Claude proxies take on
//! the content parts of Chat Completions messages.

use serde_json::{Value, json};

/// Marks the system prompt and the newest message that has text. The system prompt never
/// changes, and the newest message is the end of the prefix the next request repeats.
pub(super) fn mark_breakpoints(messages: &mut [Value]) {
    let Some((system, rest)) = messages.split_first_mut() else {
        return;
    };
    mark(system);
    if let Some(newest) = rest.iter_mut().rev().find(|message| has_text(message)) {
        mark(newest);
    }
}

fn has_text(message: &Value) -> bool {
    match &message["content"] {
        Value::String(text) => !text.is_empty(),
        Value::Array(parts) => parts.iter().any(is_text_part),
        _ => false,
    }
}

fn is_text_part(part: &Value) -> bool {
    part["type"] == "text" && part["text"].as_str().is_some_and(|text| !text.is_empty())
}

fn mark(message: &mut Value) {
    let mut parts = match message["content"].take() {
        Value::String(text) => vec![json!({"type": "text", "text": text})],
        Value::Array(parts) => parts,
        other => {
            message["content"] = other;
            return;
        }
    };
    if let Some(part) = parts.iter_mut().rev().find(|part| is_text_part(part)) {
        part["cache_control"] = json!({"type": "ephemeral"});
    }
    message["content"] = Value::Array(parts);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_the_system_prompt_and_the_newest_message_with_text() {
        let mut messages = vec![
            json!({"role": "system", "content": "rules"}),
            json!({"role": "user", "content": "read a.rs"}),
            json!({"role": "assistant", "content": "", "tool_calls": []}),
            json!({"role": "tool", "tool_call_id": "c1", "content": "fn a() {}"}),
            json!({"role": "assistant", "content": ""}),
        ];
        mark_breakpoints(&mut messages);
        let ephemeral = json!({"type": "ephemeral"});
        assert_eq!(messages[0]["content"][0]["text"], "rules");
        assert_eq!(messages[0]["content"][0]["cache_control"], ephemeral);
        assert_eq!(messages[1]["content"], "read a.rs");
        assert_eq!(messages[3]["content"][0]["cache_control"], ephemeral);
        assert_eq!(messages[4]["content"], "");
    }

    #[test]
    fn marks_the_text_part_of_a_message_with_images() {
        let mut messages = vec![
            json!({"role": "system", "content": "rules"}),
            json!({"role": "user", "content": [
                {"type": "text", "text": "what is this?"},
                {"type": "image_url", "image_url": {"url": "data:image/png;base64,cG5n"}}
            ]}),
        ];
        mark_breakpoints(&mut messages);
        assert_eq!(
            messages[1]["content"][0]["cache_control"],
            json!({"type": "ephemeral"})
        );
        assert!(messages[1]["content"][1].get("cache_control").is_none());
    }
}
