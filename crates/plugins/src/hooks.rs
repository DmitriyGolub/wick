//! Hook scripts in the Claude Code format, so existing scripts run unchanged.
//!
//! Each matching command gets the event as JSON on stdin (`session_id`, `transcript_path`,
//! `cwd`, `permission_mode`, `hook_event_name`, and per event `tool_name`, `tool_input`,
//! `tool_use_id`, `tool_response`, `prompt`, `source`, `stop_hook_active`). Exit code 2 blocks
//! and stderr says why; exit 0 may print JSON with `decision`, `continue`, `systemMessage` and
//! `hookSpecificOutput`. Matching commands of one event run in parallel, the same command once.
//! A `PreToolUse` hook that times out blocks the call unless it sets `onFailure = "continue"`;
//! other failures only show a notice unless it sets `onFailure = "block"`.

mod names;
mod output;
mod process;
pub mod settings;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde_json::{Value, json};
use wick_agent::hooks::{HookDecision, HookEvent, HookOutcome, HookSession, Hooks};

use process::Exit;
use settings::{EVENTS, HookCommand, HookSettings, Matcher, OnFailure};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(600);

struct Group {
    event: String,
    matcher: Matcher,
    commands: Vec<HookCommand>,
}

/// The hooks from all settings, ready to run.
pub struct HookRunner {
    groups: Vec<Group>,
    /// Set by Esc: running hooks are killed, as tools are.
    cancel: Arc<AtomicBool>,
    /// Variables taken out of a hook's environment besides wick's keys; `None` passes them all.
    hidden_environment: Option<Vec<String>>,
}

impl HookRunner {
    /// Takes settings in order; a command that appears twice for one event runs once.
    pub fn new(sources: &[HookSettings], cancel: Arc<AtomicBool>) -> Result<Self, String> {
        let mut groups = Vec::new();
        for source in sources {
            for (event, matchers) in source {
                for group in matchers {
                    groups.push(Group {
                        event: event.clone(),
                        matcher: Matcher::parse(&group.matcher)?,
                        commands: group
                            .hooks
                            .iter()
                            .filter(|hook| hook.kind == "command" && !hook.command.is_empty())
                            .cloned()
                            .collect(),
                    });
                }
            }
        }
        Ok(Self {
            groups,
            cancel,
            hidden_environment: Some(Vec::new()),
        })
    }

    /// Also takes `names`, such as the key variables of configured providers, out of a hook's
    /// environment.
    #[must_use]
    pub fn hiding(mut self, names: &[String]) -> Self {
        if let Some(hidden) = &mut self.hidden_environment {
            hidden.extend_from_slice(names);
        }
        self
    }

    /// `[hooks] pass_keys = true`: hooks see every variable wick sees, keys included.
    #[must_use]
    pub fn passing_keys(mut self) -> Self {
        self.hidden_environment = None;
        self
    }

    pub fn is_empty(&self) -> bool {
        !self
            .groups
            .iter()
            .any(|group| EVENTS.contains(&group.event.as_str()) && !group.commands.is_empty())
    }

    fn matching(&self, event: &str, names: &[&str]) -> Vec<&HookCommand> {
        let mut found: Vec<&HookCommand> = Vec::new();
        for group in self.groups.iter().filter(|group| group.event == event) {
            if names.is_empty() || group.matcher.matches(names) {
                for command in &group.commands {
                    if !found.iter().any(|seen| seen.command == command.command) {
                        found.push(command);
                    }
                }
            }
        }
        found
    }
}

impl Hooks for HookRunner {
    fn run(&self, session: &HookSession, event: &HookEvent) -> HookOutcome {
        let (name, tool) = event_name(event);
        let match_names: Vec<&str> = match (event, tool) {
            (_, Some(tool)) => vec![names::claude_name(tool), tool],
            (HookEvent::SessionStart { source }, None) => vec![source],
            _ => vec![],
        };
        let commands = self.matching(name, &match_names);
        if commands.is_empty() {
            return HookOutcome::default();
        }
        let inputs = stdin_payloads(session, event, name);
        let jobs: Vec<(&HookCommand, &Value)> = inputs
            .iter()
            .flat_map(|input| commands.iter().map(move |command| (*command, input)))
            .collect();
        let outcomes: Vec<HookOutcome> = std::thread::scope(|scope| {
            let handles: Vec<_> = jobs
                .iter()
                .map(|(command, input)| {
                    scope.spawn(|| {
                        let hidden = self.hidden_environment.as_deref();
                        run_one(command, input, name, session.cwd, &self.cancel, hidden)
                    })
                })
                .collect();
            handles
                .into_iter()
                .filter_map(|handle| handle.join().ok())
                .collect()
        });
        let mut combined = combine(outcomes);
        if let (Some(tool), Some(input)) = (tool, combined.input.take()) {
            combined.input = (inputs.len() == 1).then(|| names::wick_input(tool, &input));
        }
        combined
    }
}

fn run_one(
    command: &HookCommand,
    input: &Value,
    event: &str,
    cwd: &Path,
    cancel: &AtomicBool,
    hidden: Option<&[String]>,
) -> HookOutcome {
    let timeout = command.timeout.map_or(DEFAULT_TIMEOUT, Duration::from_secs);
    let input = input.to_string();
    let ran = process::run(&command.command, &input, cwd, timeout, cancel, hidden);
    let on_failure =
        command
            .on_failure
            .unwrap_or(if event == "PreToolUse" && ran.exit == Exit::TimedOut {
                OnFailure::Block
            } else {
                OnFailure::Continue
            });
    let mut outcome = output::interpret(event, &command.command, &ran, on_failure);
    if outcome.decision == Some(HookDecision::Block) && outcome.reason.is_empty() {
        outcome.reason = format!("blocked by hook `{}`", command.command);
    }
    if outcome.decision == Some(HookDecision::Ask) && !outcome.reason.is_empty() {
        outcome.notices.push(outcome.reason.clone());
    }
    outcome
}

/// Block beats ask, ask beats allow; everything else adds up.
fn combine(outcomes: Vec<HookOutcome>) -> HookOutcome {
    let rank = |decision: Option<HookDecision>| match decision {
        Some(HookDecision::Block) => 3,
        Some(HookDecision::Ask) => 2,
        Some(HookDecision::Allow) => 1,
        None => 0,
    };
    let mut combined = HookOutcome::default();
    let mut reasons = Vec::new();
    for outcome in outcomes {
        if rank(outcome.decision) > rank(combined.decision) {
            combined.decision = outcome.decision;
            reasons.clear();
        }
        if outcome.decision == combined.decision && !outcome.reason.is_empty() {
            reasons.push(outcome.reason);
        }
        combined.input = outcome.input.or(combined.input);
        combined.context.extend(outcome.context);
        combined.stop = combined.stop.or(outcome.stop);
        combined.notices.extend(outcome.notices);
    }
    combined.reason = reasons.join("\n");
    combined
}

fn event_name<'event>(event: &HookEvent<'event>) -> (&'static str, Option<&'event str>) {
    match event {
        HookEvent::SessionStart { .. } => ("SessionStart", None),
        HookEvent::UserPromptSubmit { .. } => ("UserPromptSubmit", None),
        HookEvent::PreToolUse { tool, .. } => ("PreToolUse", Some(tool)),
        HookEvent::PostToolUse {
            tool,
            is_error: true,
            ..
        } => ("PostToolUseFailure", Some(tool)),
        HookEvent::PostToolUse { tool, .. } => ("PostToolUse", Some(tool)),
        HookEvent::Stop { .. } => ("Stop", None),
    }
}

/// The JSON each hook reads on stdin; a tool call on several files gives one per file.
fn stdin_payloads(session: &HookSession, event: &HookEvent, name: &str) -> Vec<Value> {
    let common = json!({
        "session_id": session.session_id,
        "transcript_path": session.transcript_path,
        "cwd": session.cwd,
        "permission_mode": session.permission_mode,
        "hook_event_name": name,
    });
    let with = |extra: Value| {
        let mut payload = common.clone();
        if let (Some(fields), Value::Object(extra)) = (payload.as_object_mut(), extra) {
            fields.extend(extra);
        }
        payload
    };
    match *event {
        HookEvent::SessionStart { source } => vec![with(json!({"source": source}))],
        HookEvent::UserPromptSubmit { prompt } => vec![with(json!({"prompt": prompt}))],
        HookEvent::Stop {
            active,
            last_message,
        } => vec![with(
            json!({"stop_hook_active": active, "last_assistant_message": last_message}),
        )],
        HookEvent::PreToolUse {
            tool,
            call_id,
            input,
        } => names::claude_inputs(tool, input, session.cwd)
            .into_iter()
            .map(|tool_input| {
                with(json!({"tool_name": names::claude_name(tool), "tool_input": tool_input, "tool_use_id": call_id}))
            })
            .collect(),
        HookEvent::PostToolUse {
            tool,
            call_id,
            input,
            output,
            is_error,
        } => names::claude_inputs(tool, input, session.cwd)
            .into_iter()
            .map(|tool_input| {
                let response = names::tool_response(tool, &tool_input, output);
                let mut extra = json!({"tool_name": names::claude_name(tool), "tool_input": tool_input, "tool_use_id": call_id, "tool_response": response});
                if is_error {
                    extra["error"] = json!(output);
                }
                with(extra)
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests;
