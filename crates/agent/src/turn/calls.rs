use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use wick_wire::{ContentBlock, Message, Role};

use super::draft::PendingCall;
use super::{Agent, Host, ToolReply};
use crate::bus::{AgentEvent, Answer};
use crate::permissions::Decision;

/// How much of an MCP call's arguments the one-line summary shows.
const SUMMARY_CHARS: usize = 120;

const CUT_BY_LIMIT: &str =
    "your reply was cut at the output token limit; call the tool again with shorter arguments";

/// Runs every call from one reply and returns one user message with all results.
pub fn run_all(
    agent: &mut Agent,
    host: &mut dyn Host,
    calls: &[PendingCall],
    cut: bool,
) -> Message {
    let content = calls
        .iter()
        .map(|call| {
            let reply = if cut {
                ToolReply::text(CUT_BY_LIMIT, true)
            } else if agent.cancel.load(Ordering::Relaxed) {
                ToolReply::text("cancelled by the user", true)
            } else {
                run_one(agent, host, call)
            };
            let mut content = vec![ContentBlock::Text { text: reply.text }];
            content.extend(reply.images);
            ContentBlock::ToolResult {
                call_id: call.id.clone(),
                content,
                is_error: reply.is_error,
            }
        })
        .collect();
    Message {
        role: Role::User,
        content,
    }
}

fn run_one(agent: &mut Agent, host: &mut dyn Host, call: &PendingCall) -> ToolReply {
    let arguments = match parse_arguments(&call.arguments) {
        Ok(arguments) => arguments,
        Err(error) => {
            return ToolReply::text(error, true);
        }
    };
    let summary = summary(&call.name, &arguments);
    let allowed = match agent
        .permissions
        .decide(&call.name, &arguments, &agent.root)
    {
        Decision::Allow => Ok(()),
        Decision::Deny(reason) => Err(format!("denied: {reason}")),
        Decision::Ask => ask(agent, host, call, &arguments, &summary),
    };
    if let Err(text) = allowed {
        return ToolReply::text(text, true);
    }
    host.event(AgentEvent::ToolStart {
        id: call.id.clone(),
        name: call.name.clone(),
        summary,
    });
    let reply = host.run_tool(&call.name, &arguments);
    host.event(AgentEvent::ToolEnd {
        id: call.id.clone(),
        is_error: reply.is_error,
    });
    reply
}

fn ask(
    agent: &mut Agent,
    host: &mut dyn Host,
    call: &PendingCall,
    arguments: &Value,
    summary: &str,
) -> Result<(), String> {
    host.event(AgentEvent::Approval {
        id: call.id.clone(),
        tool: call.name.clone(),
        summary: summary.into(),
    });
    match host.approve(&call.name, arguments, summary) {
        Answer::Yes => Ok(()),
        Answer::Always | Answer::AlwaysInProject => {
            agent.permissions.allow_always(&call.name, arguments);
            Ok(())
        }
        Answer::No { reason } if reason.is_empty() => Err("the user declined this call".into()),
        Answer::No { reason } => Err(format!("the user declined this call: {reason}")),
    }
}

/// Models send `""` for calls without arguments and sometimes wrap JSON in a code fence.
fn parse_arguments(raw: &str) -> Result<Value, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(json!({}));
    }
    let unfenced = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .and_then(|inner| inner.strip_suffix("```"))
        .unwrap_or(trimmed);
    serde_json::from_str(unfenced.trim())
        .map_err(|error| format!("arguments are not valid JSON ({error}); send a JSON object"))
}

pub fn summary(tool: &str, arguments: &Value) -> String {
    if let Some(paths) = arguments["paths"].as_array() {
        return paths
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
    }
    if tool.starts_with("mcp__") {
        let compact = arguments.to_string();
        return match compact.char_indices().nth(SUMMARY_CHARS) {
            Some((end, _)) => format!("{}…", &compact[..end]),
            None => compact,
        };
    }
    let key = match tool {
        "bash" => "command",
        "grep" | "glob" => "pattern",
        _ => "path",
    };
    arguments[key].as_str().unwrap_or_default().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repairs_empty_and_fenced_arguments() {
        assert_eq!(parse_arguments("").unwrap(), json!({}));
        assert_eq!(
            parse_arguments("```json\n{\"a\":1}\n```").unwrap(),
            json!({"a": 1})
        );
        assert!(
            parse_arguments("{bad")
                .unwrap_err()
                .contains("not valid JSON")
        );
    }
}
