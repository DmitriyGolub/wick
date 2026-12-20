//! Where the agent loop calls its hooks.

use serde_json::Value;
use wick_wire::{ContentBlock, Message};

use super::{Agent, Host};
use crate::bus::AgentEvent;
use crate::hooks::{HookDecision, HookEvent, HookOutcome, HookSession};
use crate::permissions::Mode;

/// How many times in a row stop hooks may send the model back to work.
pub const STOP_HOOK_LIMIT: usize = 8;

/// What the `PreToolUse` hooks want done with one call.
pub struct ToolGate {
    pub decision: Option<HookDecision>,
    pub reason: String,
    pub input: Option<Value>,
    pub context: Vec<String>,
}

impl Agent {
    /// Runs the `SessionStart` hooks; what they say reaches the model with the next prompt.
    pub fn start_session(&mut self, source: &str) {
        let outcome = self.hook(&HookEvent::SessionStart { source });
        self.hooks.context.extend(outcome.context);
    }

    pub(super) fn hook(&mut self, event: &HookEvent) -> HookOutcome {
        let Some(runner) = &self.hooks.runner else {
            return HookOutcome::default();
        };
        let session_id = self
            .session
            .as_ref()
            .and_then(|log| log.path.file_stem())
            .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
        let session = HookSession {
            session_id: &session_id,
            transcript_path: self.session.as_ref().map(|log| log.path.as_path()),
            cwd: &self.root,
            permission_mode: permission_mode(self.permissions.mode),
        };
        let mut outcome = runner.run(&session, event);
        self.hooks.notices.append(&mut outcome.notices);
        if let Some(reason) = outcome.stop.take() {
            self.hooks.stopped = Some(reason);
        }
        outcome
    }

    pub(super) fn show_hook_notices(&mut self, host: &mut dyn Host) {
        for notice in std::mem::take(&mut self.hooks.notices) {
            host.event(AgentEvent::Notice(notice));
        }
    }

    /// Runs the `UserPromptSubmit` hooks. `Err` carries the reason when a hook blocks the prompt.
    /// A subagent's brief is not the user's prompt, so its hooks skip it, as they skip its `Stop`.
    pub(super) fn submit(
        &mut self,
        mut message: Message,
        host: &mut dyn Host,
    ) -> Result<Message, String> {
        if self.subagent {
            return Ok(message);
        }
        let prompt = message
            .content
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Text { text } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let outcome = self.hook(&HookEvent::UserPromptSubmit { prompt: &prompt });
        self.show_hook_notices(host);
        if let Some(reason) = self.hooks.stopped.take() {
            return Err(reason);
        }
        if outcome.decision == Some(HookDecision::Block) {
            return Err(outcome.reason);
        }
        let mut context = std::mem::take(&mut self.hooks.context);
        context.extend(outcome.context);
        message
            .content
            .extend(context.into_iter().map(|text| ContentBlock::Text {
                text: format!("\n\n{}", hook_context(&text)),
            }));
        Ok(message)
    }

    /// Runs the `Stop` hooks when the model answers. `Some` carries what to tell the model when
    /// a hook sends it back to work.
    pub(super) fn stop_hook(
        &mut self,
        host: &mut dyn Host,
        answer: &str,
        continued: usize,
    ) -> Option<String> {
        if self.subagent {
            return None;
        }
        let outcome = self.hook(&HookEvent::Stop {
            active: continued > 0,
            last_message: answer,
        });
        self.show_hook_notices(host);
        if self.hooks.stopped.take().is_some() || continued >= STOP_HOOK_LIMIT {
            return None;
        }
        if outcome.decision != Some(HookDecision::Block) {
            return None;
        }
        host.event(AgentEvent::Notice(format!(
            "a stop hook sent the model back: {}",
            outcome.reason
        )));
        let mut lines = outcome.context;
        lines.insert(0, outcome.reason);
        Some(hook_context(&lines.join("\n")))
    }

    pub(super) fn pre_tool(&mut self, tool: &str, call_id: &str, input: &Value) -> ToolGate {
        let outcome = self.hook(&HookEvent::PreToolUse {
            tool,
            call_id,
            input,
        });
        ToolGate {
            decision: outcome.decision,
            reason: outcome.reason,
            input: outcome.input,
            context: outcome.context,
        }
    }

    /// Runs the `PostToolUse` hooks and returns what they add to the tool result.
    pub(super) fn post_tool(
        &mut self,
        tool: &str,
        call_id: &str,
        input: &Value,
        output: &str,
        is_error: bool,
    ) -> Vec<String> {
        let outcome = self.hook(&HookEvent::PostToolUse {
            tool,
            call_id,
            input,
            output,
            is_error,
        });
        let mut lines = outcome.context;
        if outcome.decision == Some(HookDecision::Block) {
            lines.insert(0, outcome.reason);
        }
        lines
    }
}

/// Hook text the model reads, marked so it is not taken for the user's own words.
pub fn hook_context(text: &str) -> String {
    format!("[hook]\n{}", text.trim())
}

/// Permission modes under the names Claude Code hooks expect.
fn permission_mode(mode: Mode) -> &'static str {
    match mode {
        Mode::Plan => "plan",
        Mode::Ask => "default",
        Mode::AutoEdit => "acceptEdits",
        Mode::Yolo => "bypassPermissions",
    }
}

#[cfg(test)]
mod tests;
