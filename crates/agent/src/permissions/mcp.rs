//! MCP tools in rules. `mcp__server__tool` names one tool; `mcp__server` and `mcp__server__*`
//! name every tool of a server; `mcp.server.tool` is the same rule in the spelling of the docs.
//! A pattern is compared with the arguments as compact JSON, `*` standing for any text.

use serde_json::Value;

use super::{Decision, Mode};

pub const PREFIX: &str = "mcp__";

pub fn is_mcp(tool: &str) -> bool {
    tool.starts_with(PREFIX)
}

pub fn normalize(tool: &str) -> String {
    let Some(rest) = tool.strip_prefix("mcp.") else {
        return tool.to_owned();
    };
    match rest.split_once('.') {
        Some((server, name)) => format!("{PREFIX}{server}__{name}"),
        None => format!("{PREFIX}{rest}"),
    }
}

pub fn names_match(rule: &str, tool: &str) -> bool {
    if rule == tool {
        return true;
    }
    let Some(rule_rest) = rule.strip_prefix(PREFIX) else {
        return false;
    };
    let server = rule_rest.strip_suffix("__*").unwrap_or(rule_rest);
    !server.contains("__")
        && tool
            .strip_prefix(PREFIX)
            .and_then(|rest| rest.strip_prefix(server))
            .is_some_and(|rest| rest.starts_with("__"))
}

pub fn target(arguments: &Value) -> String {
    arguments.to_string()
}

/// `*` matches any run of characters, everything else matches itself.
pub fn wildcard(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut at_pattern, mut at_text) = (0, 0);
    let mut last_star: Option<(usize, usize)> = None;
    while at_text < text.len() {
        if pattern.get(at_pattern) == Some(&'*') {
            last_star = Some((at_pattern, at_text));
            at_pattern += 1;
        } else if pattern.get(at_pattern) == Some(&text[at_text]) {
            at_pattern += 1;
            at_text += 1;
        } else if let Some((star, matched)) = last_star {
            at_pattern = star + 1;
            at_text = matched + 1;
            last_star = Some((star, matched + 1));
        } else {
            return false;
        }
    }
    pattern[at_pattern..]
        .iter()
        .all(|character| *character == '*')
}

/// Without a rule an MCP tool asks; plan mode refuses it unless the server marks it read-only,
/// and asks even then, because the server's own hints are not proof.
pub fn by_mode(tool: &str, mode: Mode, read_only: bool) -> Decision {
    match mode {
        Mode::Yolo => Decision::Allow,
        Mode::Plan if !read_only => Decision::Deny(format!(
            "plan mode: {tool} is not marked read-only by its server"
        )),
        _ => Decision::Ask,
    }
}
