//! Permission modes in the conversation: `/plan` and Shift+Tab switch them, and the model is
//! told when plan mode starts or ends, in the prompt itself, so the cached prefix stays as it was.

use wick_agent::permissions::{Mode, PLAN_OFF, PLAN_ON};
use wick_wire::{ContentBlock, Message, Role};

use super::Interface;

const CYCLE: [&str; 3] = ["ask", "auto-edit", "plan"];
const CARRY_OUT: &str = "Carry out the plan.";
/// The mode a plan is carried out in when the user did not pick another.
const CARRY_OUT_MODE: &str = "auto-edit";

impl Interface {
    /// `/plan`: into plan mode, or back to the mode used before it.
    pub(super) fn toggle_plan(&mut self) {
        let next = if self.modes.current == "plan" {
            std::mem::take(&mut self.modes.before_plan)
        } else {
            "plan".to_owned()
        };
        self.set_mode(if next.is_empty() { "ask".into() } else { next });
    }

    /// `/plan TASK`: plan mode, staying in it when already there, and the task sent.
    pub(super) fn plan_task(&mut self, task: &str) {
        if self.modes.current != "plan" {
            self.toggle_plan();
        }
        self.send(task, None);
    }

    /// `/mode` shows the mode, `/mode NAME` switches to it.
    pub(super) fn mode_command(&mut self, wanted: Option<&str>) {
        let Some(wanted) = wanted else {
            let text = format!(
                "mode is {} · /mode ask, auto-edit, plan or yolo",
                self.modes.current
            );
            self.say(&text);
            return;
        };
        if Mode::parse(wanted).is_none() {
            self.say(&format!(
                "unknown mode {wanted}; use ask, auto-edit, plan or yolo"
            ));
            return;
        }
        self.set_mode(wanted.to_owned());
    }

    /// Enter under a plan: leaves plan mode for auto-edit, or the mode picked with Shift+Tab,
    /// and asks the model to carry the plan out.
    pub(super) fn carry_out_plan(&mut self) {
        self.hints.plan_offer = false;
        if self.modes.current == "plan" {
            self.modes.before_plan.clear();
            self.set_mode(CARRY_OUT_MODE.to_owned());
        }
        self.start(CARRY_OUT);
    }

    /// The line under a plan that says what Enter does.
    pub(super) fn plan_offer_line(&self) -> Option<String> {
        if !self.hints.plan_offer || !self.editor.is_empty() || self.turn.started.is_some() {
            return None;
        }
        let mode = carry_out_mode(&self.modes.current);
        Some(format!(
            "Enter: carry out this plan in {mode} · Shift+Tab: other mode · keep typing to refine"
        ))
    }

    /// Shift+Tab: ask → auto-edit → plan → ask.
    pub(super) fn cycle_mode(&mut self) {
        let position = CYCLE.iter().position(|mode| *mode == self.modes.current);
        let next = position.map_or(CYCLE[0], |index| CYCLE[(index + 1) % CYCLE.len()]);
        self.set_mode(next.to_owned());
    }

    /// Switches the agent to `mode`; going into plan remembers the mode to go back to.
    pub(super) fn set_mode(&mut self, mode: String) {
        let Some(session) = self.session.as_mut() else {
            self.say("wait for the turn to end");
            return;
        };
        let Some(parsed) = Mode::parse(&mode) else {
            return;
        };
        session.agent.permissions.mode = parsed;
        if parsed == Mode::Plan && self.modes.current != "plan" {
            self.modes.before_plan = std::mem::replace(&mut self.modes.current, mode);
        } else {
            self.modes.current = mode;
        }
        if parsed == Mode::Plan {
            self.say(
                "plan mode: wick reads and plans, changes nothing · /plan or Shift+Tab leaves it",
            );
        } else {
            self.say(&format!("mode is now {}", self.modes.current));
        }
    }

    /// The note to put before the prompt when the model does not yet know the current mode.
    pub(super) fn mode_note(&self, history: &[Message]) -> Option<&'static str> {
        let planning = self.modes.current == "plan";
        (planning != plan_told(history)).then_some(if planning { PLAN_ON } else { PLAN_OFF })
    }
}

/// The mode a plan made in `current` is carried out in: plan itself never changes files.
fn carry_out_mode(current: &str) -> &str {
    if current == "plan" {
        CARRY_OUT_MODE
    } else {
        current
    }
}

/// Whether the last mode note in the history turned plan mode on.
fn plan_told(history: &[Message]) -> bool {
    history
        .iter()
        .rev()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| message.content.iter().rev())
        .find_map(|block| match block {
            ContentBlock::Text { text } if text == PLAN_ON => Some(true),
            ContentBlock::Text { text } if text == PLAN_OFF => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_is_carried_out_in_auto_edit_or_the_mode_picked() {
        assert_eq!(carry_out_mode("plan"), "auto-edit");
        assert_eq!(carry_out_mode("yolo"), "yolo");
    }

    #[test]
    fn the_last_note_decides_what_the_model_was_told() {
        let note = |text: &str| Message {
            role: Role::User,
            content: vec![ContentBlock::Text { text: text.into() }],
        };
        assert!(!plan_told(&[]));
        assert!(plan_told(&[note(PLAN_ON), note("plan it")]));
        assert!(!plan_told(&[note(PLAN_ON), note(PLAN_OFF)]));
    }
}
