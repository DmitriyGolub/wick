//! Reads what one hook said: its exit code, then JSON or plain text on stdout.

use serde_json::Value;
use wick_agent::hooks::{HookDecision, HookOutcome};

use super::process::{Exit, Ran};
use super::settings::OnFailure;

/// Events whose plain stdout reaches the model, as in Claude Code.
const STDOUT_IS_CONTEXT: [&str; 2] = ["UserPromptSubmit", "SessionStart"];
/// Events where exit code 2 only shows stderr to the user.
const STDERR_TO_USER: [&str; 1] = ["SessionStart"];

pub fn interpret(event: &str, command: &str, ran: &Ran, on_failure: OnFailure) -> HookOutcome {
    match &ran.exit {
        Exit::Code(0) => success(event, ran.stdout.trim()),
        Exit::Code(2) if STDERR_TO_USER.contains(&event) => HookOutcome {
            notices: vec![ran.stderr.trim().to_owned()],
            ..HookOutcome::default()
        },
        Exit::Code(2) => HookOutcome {
            decision: Some(HookDecision::Block),
            reason: ran.stderr.trim().to_owned(),
            ..HookOutcome::default()
        },
        Exit::Code(code) => failure(command, &format!("exit {code}"), ran, on_failure),
        Exit::TimedOut => failure(command, "timed out", ran, on_failure),
        Exit::Failed(reason) => failure(command, reason, ran, on_failure),
    }
}

fn failure(command: &str, what: &str, ran: &Ran, on_failure: OnFailure) -> HookOutcome {
    let detail = ran.stderr.lines().next().unwrap_or_default().trim();
    let line = if detail.is_empty() {
        format!("hook `{command}`: {what}")
    } else {
        format!("hook `{command}`: {what}: {detail}")
    };
    match on_failure {
        OnFailure::Block => HookOutcome {
            decision: Some(HookDecision::Block),
            reason: line,
            ..HookOutcome::default()
        },
        OnFailure::Continue => HookOutcome {
            notices: vec![line],
            ..HookOutcome::default()
        },
    }
}

fn success(event: &str, stdout: &str) -> HookOutcome {
    match serde_json::from_str::<Value>(stdout) {
        Ok(Value::Object(fields)) => from_json(&Value::Object(fields)),
        _ if !stdout.is_empty() && STDOUT_IS_CONTEXT.contains(&event) => HookOutcome {
            context: vec![stdout.to_owned()],
            ..HookOutcome::default()
        },
        _ => HookOutcome::default(),
    }
}

fn from_json(output: &Value) -> HookOutcome {
    let specific = &output["hookSpecificOutput"];
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let mut outcome = HookOutcome::default();
    if output["continue"] == Value::Bool(false) {
        let reason = text(&output["stopReason"]);
        outcome.stop = Some(if reason.is_empty() {
            "a hook ended the turn".into()
        } else {
            reason
        });
    }
    if let Some(message) = output["systemMessage"].as_str() {
        outcome.notices.push(message.to_owned());
    }
    match output["decision"].as_str() {
        Some("block" | "deny") => outcome.decision = Some(HookDecision::Block),
        Some("approve" | "allow") => outcome.decision = Some(HookDecision::Allow),
        _ => {}
    }
    outcome.reason = text(&output["reason"]);
    let permission = match specific["permissionDecision"].as_str() {
        Some("deny") => Some(HookDecision::Block),
        Some("ask") => Some(HookDecision::Ask),
        Some("allow") => Some(HookDecision::Allow),
        _ => None,
    };
    if permission.is_some() {
        outcome.decision = permission;
        outcome.reason = text(&specific["permissionDecisionReason"]);
    }
    if specific["updatedInput"].is_object() {
        outcome.input = Some(specific["updatedInput"].clone());
    }
    if let Some(context) = specific["additionalContext"].as_str()
        && !context.trim().is_empty()
    {
        outcome.context.push(context.to_owned());
    }
    outcome
}
