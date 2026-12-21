use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use wick_wire::{ContentBlock, Message, Role};

use super::draft::PendingCall;
use super::hooked::hook_context;
use super::parallel::{self, Started};
use super::summary::summary_in;
use super::{Agent, Host, ToolReply};
use crate::bus::{AgentEvent, Answer};
use crate::hooks::HookDecision;
use crate::permissions::{Decision, Source};

const CUT_BY_LIMIT: &str =
    "your reply was cut at the output token limit; call the tool again with shorter arguments";

/// A call that passed its hooks and permissions and waits to run.
pub struct Ready {
    pub id: String,
    pub name: String,
    pub arguments: Value,
    pub summary: String,
    context: Vec<String>,
    /// It only reads, so it may run next to the calls around it.
    pub reads_only: bool,
}

/// Runs every call from one reply and returns one user message with all results. Calls that
/// only read and follow each other run at once; any other call runs alone, in its place.
/// `early` holds calls started while the reply streamed; they count only until a call that
/// may change something has run.
pub fn run_all(
    agent: &mut Agent,
    host: &mut dyn Host,
    calls: &[PendingCall],
    cut: bool,
    mut early: Started,
) -> Message {
    let mut replies: Vec<Option<ToolReply>> = calls.iter().map(|_| None).collect();
    let mut batch = Vec::new();
    for (index, call) in calls.iter().enumerate() {
        if cut {
            replies[index] = Some(ToolReply::text(CUT_BY_LIMIT, true));
            continue;
        }
        if agent.cancel.load(Ordering::Relaxed) {
            break;
        }
        match prepare(agent, host, call) {
            Err(reply) => replies[index] = Some(reply),
            Ok(ready) if ready.reads_only => batch.push((index, ready)),
            Ok(ready) => {
                parallel::run_batch(
                    agent,
                    host,
                    std::mem::take(&mut batch),
                    &mut early,
                    &mut replies,
                );
                early = Started::default();
                replies[index] = Some(run_alone(agent, host, ready));
            }
        }
    }
    if !agent.cancel.load(Ordering::Relaxed) {
        parallel::run_batch(agent, host, batch, &mut early, &mut replies);
    }
    let content = calls
        .iter()
        .zip(replies)
        .map(|(call, reply)| {
            let reply = reply.unwrap_or_else(|| ToolReply::text("cancelled by the user", true));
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

/// Parses the arguments and asks the hooks and the permissions; `Err` is the reply for a call
/// that will not run.
fn prepare(agent: &mut Agent, host: &mut dyn Host, call: &PendingCall) -> Result<Ready, ToolReply> {
    let mut arguments =
        parse_arguments(&call.arguments).map_err(|error| ToolReply::text(error, true))?;
    let gate = agent.pre_tool(&call.name, &call.id, &arguments);
    if let Some(replaced) = gate.input {
        arguments = replaced;
    }
    if call.name == "bash"
        && arguments["command"]
            .as_str()
            .is_some_and(|command| agent.permissions.runs_outside_sandbox(command))
    {
        arguments["unsandboxed"] = Value::Bool(true);
    }
    if call.name == "browser" {
        crate::permissions::without_private_fields(&mut arguments);
    }
    if let Some(described) = host.describe_call(&call.name, &arguments) {
        arguments = described;
    }
    let summary = summary_in(&call.name, &arguments, &agent.root);
    if let Some(mode) = host.requested_mode() {
        agent.permissions.mode = mode;
    }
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
        return Err(ToolReply::text(with_context(text, &gate.context), true));
    }
    if agent.cancel.load(Ordering::Relaxed) {
        return Err(ToolReply::text("stopped by the user before it ran", true));
    }
    Ok(Ready {
        reads_only: agent.permissions.reads_only(&call.name, &arguments),
        id: call.id.clone(),
        name: call.name.clone(),
        arguments,
        summary,
        context: gate.context,
    })
}

pub fn announce(host: &mut dyn Host, ready: &Ready) {
    host.event(AgentEvent::ToolStart {
        id: ready.id.clone(),
        name: ready.name.clone(),
        summary: ready.summary.clone(),
    });
}

fn run_alone(agent: &mut Agent, host: &mut dyn Host, ready: Ready) -> ToolReply {
    announce(host, &ready);
    let reply = execute(agent, host, &ready.name, &ready.arguments, &ready.summary);
    finish(agent, host, ready, reply)
}

/// Ends a call that ran: tells the host, runs the `PostToolUse` hooks and adds their context.
pub fn finish(agent: &mut Agent, host: &mut dyn Host, ready: Ready, reply: ToolReply) -> ToolReply {
    if ready.name == "skill"
        && !reply.is_error
        && let Some(name) = ready.arguments["name"].as_str()
    {
        agent.permissions.activate_skill(name);
    }
    if ready.name == "bash"
        && reply.is_error
        && ready.arguments["unsandboxed"].as_bool() != Some(true)
        && let Some(command) = ready.arguments["command"].as_str()
    {
        agent.permissions.note_sandbox_crash(command, &reply.text);
    }
    host.event(AgentEvent::ToolEnd {
        id: ready.id.clone(),
        is_error: reply.is_error,
    });
    let mut context = ready.context;
    context.extend(agent.post_tool(
        &ready.name,
        &ready.id,
        &ready.arguments,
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

/// The subagent runs inside the agent and reports its end itself; every other tool runs in the
/// host.
pub fn execute(
    agent: &mut Agent,
    host: &mut dyn Host,
    name: &str,
    arguments: &Value,
    summary: &str,
) -> ToolReply {
    if name == "bash" && agent.permissions.mode == crate::permissions::Mode::Yolo {
        let mut unsandboxed = arguments.clone();
        unsandboxed["unsandboxed"] = Value::Bool(true);
        return host.run_tool(name, &unsandboxed);
    }
    if name != super::subagent::NAME {
        return host.run_tool(name, arguments);
    }
    agent.run_subagent(host, arguments, summary)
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
        Answer::Always => {
            let root = agent.root.clone();
            let permissions = &mut agent.permissions;
            permissions.allow_always(&call.name, arguments, &root, Source::Session);
            Ok(())
        }
        Answer::AlwaysInProject => {
            let root = agent.root.clone();
            let permissions = &mut agent.permissions;
            permissions.allow_always(&call.name, arguments, &root, Source::Project);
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
