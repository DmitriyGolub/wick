use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use wick_wire::{ContentBlock, Message, Role};

use super::draft::PendingCall;
use super::hooked::hook_context;
use super::{Agent, Host, ToolReply};
use crate::bus::{AgentEvent, Answer};
use crate::hooks::HookDecision;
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
    let mut arguments = match parse_arguments(&call.arguments) {
        Ok(arguments) => arguments,
        Err(error) => {
            return ToolReply::text(error, true);
        }
    };
    let gate = agent.pre_tool(&call.name, &call.id, &arguments);
    if let Some(replaced) = gate.input {
        arguments = replaced;
    }
    let summary = summary(&call.name, &arguments);
    let allowed = match (
        gate.decision,
        agent
            .permissions
            .decide(&call.name, &arguments, &agent.root),
    ) {
        (Some(HookDecision::Block), _) => Err(format!("denied by a hook: {}", gate.reason)),
        (_, Decision::Deny(reason)) => Err(format!("denied: {reason}")),
        (Some(HookDecision::Allow), _) | (None, Decision::Allow) => Ok(()),
        (Some(HookDecision::Ask), _) | (None, Decision::Ask) => {
            ask(agent, host, call, &arguments, &summary)
        }
    };
    if let Err(text) = allowed {
        return ToolReply::text(with_context(text, &gate.context), true);
    }
    if agent.cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return ToolReply::text("stopped by the user before it ran", true);
    }
    host.event(AgentEvent::ToolStart {
        id: call.id.clone(),
        name: call.name.clone(),
        summary: summary.clone(),
    });
    let reply = execute(agent, host, &call.name, &arguments, &summary);
    if call.name == "skill"
        && !reply.is_error
        && let Some(name) = arguments["name"].as_str()
    {
        agent.permissions.activate_skill(name);
    }
    host.event(AgentEvent::ToolEnd {
        id: call.id.clone(),
        is_error: reply.is_error,
    });
    let mut context = gate.context;
    context.extend(agent.post_tool(
        &call.name,
        &call.id,
        &arguments,
        &reply.text,
        reply.is_error,
    ));
    ToolReply {
        text: with_context(reply.text, &context),
        ..reply
    }
}

fn with_context(text: String, context: &[String]) -> String {
    if context.is_empty() {
        return text;
    }
    format!("{text}\n\n{}", hook_context(&context.join("\n")))
}

/// The subagent runs inside the agent; every other tool runs in the host.
fn execute(
    agent: &mut Agent,
    host: &mut dyn Host,
    name: &str,
    arguments: &Value,
    summary: &str,
) -> ToolReply {
    if name != super::subagent::NAME {
        return host.run_tool(name, arguments);
    }
    let reply = agent.run_subagent(host, arguments);
    host.subagent_done(summary, &reply);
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
    if tool == "bash" && arguments["unsandboxed"].as_bool() == Some(true) {
        return format!(
            "{}  (without sandbox)",
            arguments["command"].as_str().unwrap_or_default()
        );
    }
    if tool == "web_fetch" {
        let url = arguments["url"].as_str().unwrap_or_default();
        return match arguments["query"]
            .as_str()
            .filter(|query| !query.is_empty())
        {
            Some(query) => format!("{url}  ({query})"),
            None => url.to_owned(),
        };
    }
    if tool == "web_search" && arguments["read"].as_u64().unwrap_or(0) > 0 {
        return format!(
            "{}  (and read the top {})",
            arguments["query"].as_str().unwrap_or_default(),
            arguments["read"]
        );
    }
    let key = match tool {
        "bash" => "command",
        "web_search" => "query",
        "grep" | "glob" => "pattern",
        "agent" => "task",
        "skill" => "name",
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

    #[test]
    fn marks_commands_that_leave_the_sandbox() {
        assert_eq!(summary("bash", &json!({"command": "ls"})), "ls");
        assert_eq!(
            summary("bash", &json!({"command": "ls", "unsandboxed": true})),
            "ls  (without sandbox)"
        );
    }

    #[test]
    fn shows_the_address_and_the_query_of_web_calls() {
        assert_eq!(
            summary(
                "web_fetch",
                &json!({"url": "https://a.example/x", "query": "cache"})
            ),
            "https://a.example/x  (cache)"
        );
        assert_eq!(summary("web_search", &json!({"query": "rust"})), "rust");
        assert_eq!(
            summary("web_search", &json!({"query": "rust", "read": 3})),
            "rust  (and read the top 3)"
        );
    }
}
