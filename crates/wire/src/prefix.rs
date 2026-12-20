//! What a request sends before the newest message, part by part, so two requests can be compared
//! and the first change that cost the server its prompt cache can be named.

use std::hash::{DefaultHasher, Hash, Hasher};

use serde_json::Value;

/// Characters of changed text shown around the first differing byte.
const NEAR_CHARACTERS: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Model,
    System,
    Tool(String),
    Message { index: usize, role: String },
}

/// One request reduced to its parts as serialized on the wire, with a hash of each.
#[derive(Debug, Clone, Default)]
pub struct PromptPrint {
    parts: Vec<(Part, u64, String)>,
}

/// The first part that differs from the previous request, said for a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrefixChange {
    pub place: String,
    pub detail: String,
}

impl PromptPrint {
    /// The print of a Chat Completions body: model, system prompt, tools in order, messages.
    pub fn of(body: &Value) -> Self {
        let mut print = Self::default();
        print.push(Part::Model, &body["model"]);
        let messages = body["messages"].as_array().map_or(&[][..], Vec::as_slice);
        let (system, rest) = match messages.split_first() {
            Some((first, rest)) if first["role"] == "system" => (Some(first), rest),
            _ => (None, messages),
        };
        if let Some(system) = system {
            print.push(Part::System, &without_cache_marks(system)["content"]);
        }
        for tool in body["tools"].as_array().into_iter().flatten() {
            let name = tool["function"]["name"].as_str().unwrap_or_default();
            print.push(Part::Tool(name.to_owned()), tool);
        }
        for (index, message) in rest.iter().enumerate() {
            let role = message["role"].as_str().unwrap_or_default().to_owned();
            print.push(Part::Message { index, role }, &without_cache_marks(message));
        }
        print
    }

    fn push(&mut self, part: Part, value: &Value) {
        let text = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let mut hasher = DefaultHasher::new();
        text.hash(&mut hasher);
        self.parts.push((part, hasher.finish(), text));
    }

    /// One hash of the whole request, for `/status`.
    pub fn hash(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        for (_, hash, _) in &self.parts {
            hash.hash(&mut hasher);
        }
        hasher.finish()
    }

    /// `None` when every part of `previous` is still here, in the same place and unchanged: the
    /// server can reuse all it cached for it.
    pub fn first_change(&self, previous: &Self) -> Option<PrefixChange> {
        let at = previous
            .parts
            .iter()
            .zip(&self.parts)
            .position(|(old, new)| old.0 != new.0 || old.1 != new.1);
        let Some(at) = at else {
            return (self.parts.len() < previous.parts.len()).then(|| PrefixChange {
                place: "history".into(),
                detail: format!(
                    "{} messages were dropped",
                    previous.messages() - self.messages()
                ),
            });
        };
        let (old, new) = (&previous.parts[at], &self.parts[at]);
        Some(match (&old.0, &new.0) {
            (Part::Model, _) => PrefixChange {
                place: "model".into(),
                detail: format!("{} → {}", old.2, new.2),
            },
            (Part::System, Part::System) => PrefixChange {
                place: "system prompt".into(),
                detail: byte_change(&old.2, &new.2),
            },
            (Part::Tool(before), Part::Tool(after)) if before == after => PrefixChange {
                place: "tool list".into(),
                detail: format!("{before} changed its description or parameters"),
            },
            (Part::Tool(_), _) | (_, Part::Tool(_)) => PrefixChange {
                place: "tool list".into(),
                detail: tool_change(&previous.tool_names(), &self.tool_names()),
            },
            (Part::Message { index, role }, _) => PrefixChange {
                place: format!("message {} ({role})", index + 1),
                detail: byte_change(&old.2, &new.2),
            },
            (Part::System, _) => PrefixChange {
                place: "system prompt".into(),
                detail: "removed".into(),
            },
        })
    }

    fn tool_names(&self) -> Vec<&str> {
        self.parts
            .iter()
            .filter_map(|(part, _, _)| match part {
                Part::Tool(name) => Some(name.as_str()),
                _ => None,
            })
            .collect()
    }

    fn messages(&self) -> usize {
        self.parts
            .iter()
            .filter(|(part, _, _)| matches!(part, Part::Message { .. }))
            .count()
    }
}

/// The message as the server caches it: a `cache_control` mark moves to the newest message on
/// every request and turns its text into one marked part, which changes no cached token.
fn without_cache_marks(message: &Value) -> Value {
    let mut message = message.clone();
    if let Some(parts) = message["content"].as_array_mut() {
        for part in parts.iter_mut() {
            if let Some(fields) = part.as_object_mut() {
                fields.remove("cache_control");
            }
        }
        if let [only] = parts.as_slice()
            && only["type"] == "text"
            && only.as_object().is_some_and(|fields| fields.len() == 2)
            && let Some(text) = only["text"].as_str()
        {
            message["content"] = Value::String(text.to_owned());
        }
    }
    message
}

/// Which tools came or went; with the same names, which one changed or that the order did.
fn tool_change(old: &[&str], new: &[&str]) -> String {
    let added: Vec<&str> = new
        .iter()
        .filter(|name| !old.contains(name))
        .copied()
        .collect();
    let removed: Vec<&str> = old
        .iter()
        .filter(|name| !new.contains(name))
        .copied()
        .collect();
    let mut said = Vec::new();
    if !added.is_empty() {
        said.push(format!("added {}", added.join(", ")));
    }
    if !removed.is_empty() {
        said.push(format!("removed {}", removed.join(", ")));
    }
    if said.is_empty() {
        said.push("order changed".into());
    }
    said.join("; ")
}

/// Where two texts part, with a little of the new text from there.
fn byte_change(old: &str, new: &str) -> String {
    let at = old
        .bytes()
        .zip(new.bytes())
        .position(|(before, after)| before != after)
        .unwrap_or_else(|| old.len().min(new.len()));
    let start = new.floor_char_boundary(at);
    let near: String = new[start..]
        .chars()
        .take(NEAR_CHARACTERS)
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    if near.is_empty() {
        format!("at byte {at}, text cut there")
    } else {
        format!("at byte {at}: \"{}\"", near.trim_end())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn body(system: &str, tools: &[&str], messages: &[&str]) -> Value {
        let mut wire = vec![json!({"role": "system", "content": system})];
        wire.extend(
            messages
                .iter()
                .map(|text| json!({"role": "user", "content": text})),
        );
        let tools: Vec<Value> = tools
            .iter()
            .map(|name| json!({"type": "function", "function": {"name": name}}))
            .collect();
        json!({"model": "m", "messages": wire, "tools": tools})
    }

    #[test]
    fn a_grown_conversation_keeps_its_prefix() {
        let before = PromptPrint::of(&body("rules", &["read"], &["hi"]));
        let after = PromptPrint::of(&body("rules", &["read"], &["hi", "more"]));
        assert_eq!(after.first_change(&before), None);
        assert_ne!(after.hash(), before.hash());
    }

    #[test]
    fn names_the_first_change() {
        let before = PromptPrint::of(&body("rules for 2026", &["read"], &["hi"]));
        let system = PromptPrint::of(&body("rules for 2027", &["read"], &["hi"]));
        assert_eq!(
            system.first_change(&before),
            Some(PrefixChange {
                place: "system prompt".into(),
                detail: "at byte 13: \"7\"".into()
            })
        );
        let tools = PromptPrint::of(&body("rules for 2026", &["read", "mcp__x"], &["hi"]));
        assert_eq!(
            tools.first_change(&before).map(|change| change.detail),
            Some("added mcp__x".into())
        );
        let message = PromptPrint::of(&body("rules for 2026", &["read"], &["hello"]));
        assert_eq!(
            message.first_change(&before).map(|change| change.place),
            Some("message 1 (user)".into())
        );
        let shorter = PromptPrint::of(&body("rules for 2026", &["read"], &[]));
        assert_eq!(
            shorter.first_change(&before).map(|change| change.detail),
            Some("1 messages were dropped".into())
        );
    }

    #[test]
    fn a_moved_cache_mark_is_no_change() {
        let marked = json!({"model": "m", "messages": [
            {"role": "system", "content": [{"type": "text", "text": "rules", "cache_control": {"type": "ephemeral"}}]},
            {"role": "user", "content": [{"type": "text", "text": "hi", "cache_control": {"type": "ephemeral"}}]},
        ]});
        let moved = json!({"model": "m", "messages": [
            {"role": "system", "content": [{"type": "text", "text": "rules", "cache_control": {"type": "ephemeral"}}]},
            {"role": "user", "content": "hi"},
            {"role": "user", "content": [{"type": "text", "text": "more", "cache_control": {"type": "ephemeral"}}]},
        ]});
        assert_eq!(
            PromptPrint::of(&moved).first_change(&PromptPrint::of(&marked)),
            None
        );
    }

    #[test]
    fn tells_reordered_tools_from_changed_ones() {
        assert_eq!(tool_change(&["a", "b"], &["b", "a"]), "order changed");
        let plain = |name: &str| json!({"type": "function", "function": {"name": name}});
        let before = PromptPrint::of(&json!({"model": "m", "tools": [plain("read")]}));
        let described =
            json!({"type": "function", "function": {"name": "read", "description": "new"}});
        let after = PromptPrint::of(&json!({"model": "m", "tools": [described]}));
        assert_eq!(
            after.first_change(&before).map(|change| change.detail),
            Some("read changed its description or parameters".into())
        );
    }
}
