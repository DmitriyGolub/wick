//! Prompt cache breakpoints in the Anthropic shape, which `OpenRouter` and Claude proxies take on
//! the content parts of Chat Completions messages.

use serde_json::{Value, json};

/// Marks the system prompt, the newest message that has text, and the newest one with text
/// before the last assistant reply. The system prompt never changes; the newest message is the
/// end of the prefix the next request repeats; the one before the reply ended the previous
/// request, so its cache entry is found even when the reply and its tool results add more than
/// the 20 blocks Anthropic looks back from a breakpoint.
pub(super) fn mark_breakpoints(messages: &mut [Value]) {
    let Some((system, rest)) = messages.split_first_mut() else {
        return;
    };
    mark(system);
    let Some(newest) = rest.iter().rposition(has_text) else {
        return;
    };
    let reply = rest[..newest]
        .iter()
        .rposition(|message| message["role"] == "assistant");
    if let Some(previous_end) = reply.and_then(|reply| rest[..reply].iter().rposition(has_text)) {
        mark(&mut rest[previous_end]);
    }
    mark(&mut rest[newest]);
}

/// Hosts that take `prompt_cache_key`, which keeps requests of one conversation on the same
/// cache; others may refuse a field they do not know.
pub fn takes_cache_key(base_url: &str) -> bool {
    let host = base_url
        .split("://")
        .nth(1)
        .unwrap_or(base_url)
        .split(['/', ':'])
        .next()
        .unwrap_or_default();
    matches!(host, "api.openai.com" | "openrouter.ai")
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
    fn marks_the_system_prompt_the_newest_message_and_the_end_before_the_reply() {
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
        assert_eq!(messages[1]["content"][0]["cache_control"], ephemeral);
        assert_eq!(messages[3]["content"][0]["cache_control"], ephemeral);
        assert_eq!(messages[4]["content"], "");
    }

    #[test]
    fn marks_where_the_previous_request_ended_before_a_reply_with_many_calls() {
        let mut messages = vec![
            json!({"role": "system", "content": "rules"}),
            json!({"role": "user", "content": "read everything"}),
            json!({"role": "assistant", "content": "", "tool_calls": []}),
        ];
        messages.extend((0..25).map(|index| json!({"role": "tool", "content": index.to_string()})));
        mark_breakpoints(&mut messages);
        let marked: Vec<usize> = messages
            .iter()
            .enumerate()
            .filter(|(_, message)| message["content"][0].get("cache_control").is_some())
            .map(|(index, _)| index)
            .collect();
        assert_eq!(marked, [0, 1, 27]);
    }

    #[test]
    fn only_known_hosts_get_a_cache_key() {
        assert!(takes_cache_key("https://api.openai.com/v1"));
        assert!(takes_cache_key("https://openrouter.ai/api/v1"));
        assert!(!takes_cache_key("http://127.0.0.1:1234/v1"));
        assert!(!takes_cache_key("https://api.deepseek.com"));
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
