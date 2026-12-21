//! Starting turns, the queue of messages typed meanwhile, and answers to the agent's questions.

use std::sync::atomic::Ordering;
use std::time::Instant;

use wick_agent::bus::Answer;
use wick_agent::permissions::Decision;
use wick_wire::{ContentBlock, Message, Role};

use super::host::Session;
use super::{Block, Interface, host};

impl Interface {
    pub(super) fn submit(&mut self) {
        if self.hints.login.is_some() {
            let text = self.editor.text();
            self.editor.clear();
            super::onboarding::entered(self, &text);
            return;
        }
        let text = self.editor.submit();
        let prompt = text.trim();
        if prompt.is_empty() {
            return;
        }
        if self.session.is_none() && !self.is_command(prompt) {
            self.queued.push(prompt.to_owned());
        } else {
            self.start(prompt);
        }
        if self.editor.is_empty() {
            self.completion.arguments = None;
        }
    }

    /// Sends the next message typed while the agent was busy.
    pub(super) fn send_queued(&mut self) {
        if self.session.is_some() && self.confirm.is_none() && !self.queued.is_empty() {
            let prompt = self.queued.remove(0);
            self.start(&prompt);
        }
    }

    pub(super) fn start(&mut self, prompt: &str) {
        self.hints.plan_offer = false;
        if prompt.starts_with('/') {
            self.run_command(prompt);
            return;
        }
        self.echo_prompt(prompt);
        self.stream.previous = Some(Block::Prompt);
        if let Some(command) = prompt.strip_prefix('!') {
            self.shell(command.trim());
            return;
        }
        if let Some(note) = super::memory::note(prompt) {
            super::memory::propose(self, note);
            return;
        }
        self.send(prompt, None);
    }

    /// A `/` line that runs here at once, even during a turn; skills wait like messages.
    fn is_command(&self, prompt: &str) -> bool {
        prompt.starts_with('/') && self.services.skills.user_note(prompt).is_none()
    }

    /// Starts a turn with `prompt`, after `note` when there is one.
    pub(super) fn send(&mut self, prompt: &str, note: Option<String>) {
        if self.model.name.is_empty() {
            super::onboarding::no_model(self);
            return;
        }
        self.turn.facts = super::status::facts(self);
        let Some(mut session) = self.session.take() else {
            return;
        };
        session.agent.sees_images = self.model.sees_images != Some(false);
        self.turn.history_before = session.agent.history.len();
        self.turn.log = session.agent.session.as_ref().map(|log| log.path.clone());
        prompt.clone_into(&mut self.turn.last_prompt);
        self.phone_turn_started(prompt);
        self.turn.cancel.store(false, Ordering::Relaxed);
        self.turn.started = Some(Instant::now());
        self.turn.count += 1;
        self.turn.tokens = 0;
        self.turn.streamed_characters = 0;
        self.turn.streaming = std::time::Duration::ZERO;
        self.turn.last_delta = None;
        self.turn.first_delta = None;
        self.turn.pieces = super::working::Pieces::default();
        self.turn.running_tool = None;
        self.turn_cost_starts();
        let mut content: Vec<ContentBlock> = self
            .mode_note(&session.agent.history)
            .map(|note| ContentBlock::Text { text: note.into() })
            .into_iter()
            .chain(
                self.shell_notes
                    .drain(..)
                    .map(|text| ContentBlock::Text { text }),
            )
            .chain(note.map(|text| ContentBlock::Text { text }))
            .collect();
        content.push(ContentBlock::Text {
            text: prompt.to_owned(),
        });
        content.extend(self.take_images(prompt));
        let message = Message {
            role: Role::User,
            content,
        };
        session.agent.budget.window = self.model.window;
        session.agent.budget.compact_at = self.model.compact_at;
        host::start_turn(session, message, self.sender.clone());
    }

    /// `!command`: runs it as the bash tool would, under the same deny rules and mode; the user
    /// typed it, so it does not ask. Command and output go to the model with the next prompt.
    fn shell(&mut self, command: &str) {
        let Some(session) = self.session.take() else {
            return;
        };
        let arguments = serde_json::json!({ "command": command });
        let decision = session
            .agent
            .permissions
            .decide("bash", &arguments, &session.agent.root);
        if let Decision::Deny(reason) = decision {
            self.session = Some(session);
            self.say(&format!("not run: {reason}"));
            return;
        }
        self.turn.cancel.store(false, Ordering::Relaxed);
        self.turn.started = Some(Instant::now());
        self.turn.running_tool = Some(("bash".into(), command.to_owned()));
        self.turn.tool_started = Some(Instant::now());
        host::start_shell(session, command.to_owned(), self.sender.clone());
    }

    pub(super) fn shell_done(
        &mut self,
        session: Box<Session>,
        command: &str,
        output: &str,
        is_error: bool,
    ) {
        self.session = Some(session);
        self.turn.started = None;
        self.flush_explored();
        self.stream.step_shown = false;
        self.tool_done(host::ToolResult {
            summary: Some(command.to_owned()),
            name: "bash".into(),
            output: output.to_owned(),
            is_error,
            change: None,
            by_user: true,
        });
        self.turn.running_tool = None;
        self.finished.push(String::new());
        self.shell_notes
            .push(format!("I ran this command myself:\n$ {command}\n{output}"));
    }

    pub(super) fn answer(&mut self, answer: Answer) {
        self.answer_from(answer, None);
    }

    /// Answers the waiting question; `button` is the phone's press when the answer came from it.
    pub(super) fn answer_from(&mut self, answer: Answer, button: Option<String>) {
        let Some(approval) = self.approval.take() else {
            return;
        };
        self.tell_phone(|remote| remote.settle(&answer, button));
        let line = super::approval::settled(self.painter, &approval, &answer);
        if !self.stream.exploring.steps.is_empty() {
            self.flush_explored();
            self.finished.push(String::new());
        }
        self.finished.push(line);
        let _ = approval.reply.send(answer);
    }

    pub(super) fn interrupt(&mut self) {
        self.turn.cancel.store(true, Ordering::Relaxed);
        self.answer(Answer::No {
            reason: "the user stopped the turn".into(),
        });
    }
}
