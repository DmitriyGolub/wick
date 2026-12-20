//! A server's tools under the names the model sees: `mcp__<server>__<tool>`, with characters
//! the model APIs do not take replaced and the length kept within 64.

use serde_json::{Value, json};
use wick_wire::ToolSpec;

pub const PREFIX: &str = "mcp__";
const LONGEST_NAME: usize = 64;
const LONGEST_DESCRIPTION: usize = 2048;

#[derive(Debug, Clone, PartialEq)]
pub struct RemoteTool {
    /// The name the model calls.
    pub exposed: String,
    /// The name the server knows.
    pub name: String,
    pub description: String,
    pub schema: Value,
    pub read_only: bool,
}

impl RemoteTool {
    pub fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: self.exposed.clone(),
            description: self.description.clone(),
            parameters: self.schema.clone(),
        }
    }
}

pub fn exposed_name(server: &str, tool: &str) -> String {
    format!("{PREFIX}{}__{}", clean(server), clean(tool))
        .chars()
        .take(LONGEST_NAME)
        .collect()
}

fn clean(name: &str) -> String {
    name.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '_' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect()
}

/// The tools of one `tools/list` answer, gathered over pages. A name that comes twice after
/// cleaning keeps its first tool.
pub fn add_tools(server: &str, listed: &Value, tools: &mut Vec<RemoteTool>) {
    for tool in listed.as_array().into_iter().flatten() {
        let Some(name) = tool["name"].as_str() else {
            continue;
        };
        let exposed = exposed_name(server, name);
        if tools.iter().any(|known| known.exposed == exposed) {
            continue;
        }
        let description = tool["description"]
            .as_str()
            .or_else(|| tool["title"].as_str())
            .unwrap_or_default();
        let schema = match &tool["inputSchema"] {
            Value::Object(schema) => Value::Object(schema.clone()),
            _ => json!({"type": "object"}),
        };
        tools.push(RemoteTool {
            exposed,
            name: name.to_owned(),
            description: description.chars().take(LONGEST_DESCRIPTION).collect(),
            schema,
            read_only: tool["annotations"]["readOnlyHint"] == Value::Bool(true),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_cleaned_prefixed_and_kept_short() {
        assert_eq!(
            exposed_name("git hub", "admin.tools.list"),
            "mcp__git_hub__admin_tools_list"
        );
        assert_eq!(exposed_name("s", &"x".repeat(100)).len(), 64);
    }

    #[test]
    fn reads_tools_and_their_read_only_hint() {
        let mut tools = Vec::new();
        add_tools(
            "docs",
            &json!([
                {"name": "search", "description": "Find pages",
                 "inputSchema": {"type": "object", "properties": {"q": {"type": "string"}}},
                 "annotations": {"readOnlyHint": true}},
                {"name": "write", "title": "Write a page"},
                {"name": "search"},
            ]),
            &mut tools,
        );
        assert_eq!(tools.len(), 2);
        assert!(tools[0].read_only && !tools[1].read_only);
        assert_eq!(tools[1].description, "Write a page");
        assert_eq!(tools[1].schema, json!({"type": "object"}));
    }
}
