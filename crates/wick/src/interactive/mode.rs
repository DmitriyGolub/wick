//! Permission modes in the conversation: `/plan` and Shift+Tab switch them, and the model is
//! told when plan mode starts or ends, in the prompt itself, so the cached prefix stays as it was.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use wick_agent::permissions::{Mode, PLAN_OFF, PLAN_ON};
use wick_wire::{ContentBlock, Message, Role};

use super::Interface;
use crate::style::Color;

const CYCLE: [&str; 4] = ["ask", "auto-edit", "plan", "yolo"];
const CARRY_OUT: &str = "Carry out the plan.";
const CARRY_OUT_EDITED: &str = "Carry out this plan:";
/// The ways on after a plan, and the mode each carries it out in; `None` keeps planning.
const PLAN_CHOICES: [(&str, Option<&str>); 3] = [
    ("carry out in auto-edit", Some("auto-edit")),
    ("carry out, asking before each edit", Some("ask")),
    ("keep planning", None),
];

/// The colour of the prompt mark and of the mode in the footer.
pub fn color(mode: &str) -> Color {
    match mode {
        "auto-edit" => Color::Amber,
        "plan" => Color::Leaf,
        "yolo" => Color::Rose,
        _ => Color::Moss,
    }
}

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

    /// Leaves plan mode for `mode` and asks the model to carry out the plan, or `edited`, the
    /// plan as the user changed it.
    fn carry_out_plan(&mut self, mode: &str, edited: Option<String>) {
        self.hints.plan_offer = false;
        if self.modes.current != mode {
            self.modes.before_plan.clear();
            self.set_mode(mode.to_owned());
        }
        match edited {
            Some(plan) => self.start(&format!("{CARRY_OUT_EDITED}\n{plan}")),
            None => self.start(CARRY_OUT),
        }
    }

    /// The plan stays unexecuted and the mode stays plan; a line says how to leave it.
    fn keep_planning(&mut self) {
        self.hints.plan_offer = false;
        self.say("kept planning · type to refine the plan, Shift+Tab or /plan leaves plan mode");
        self.finished.push(String::new());
    }

    fn plan_offered(&self) -> bool {
        self.hints.plan_offer && self.editor.is_empty() && self.turn.started.is_none()
    }

    /// The list under a plan: carry it out in one of two modes, or keep planning.
    pub(super) fn plan_offer_lines(&self) -> Vec<String> {
        if !self.plan_offered() {
            return Vec::new();
        }
        let painter = self.painter;
        let keys = "↑↓ Enter · Ctrl+G edits the plan first · keep typing to refine";
        let mut lines = vec![crate::render::question_line(
            painter,
            "carry out this plan?",
            keys,
        )];
        for (index, (text, _)) in PLAN_CHOICES.iter().enumerate() {
            let text = format!("{} {text}", index + 1);
            lines.push(if index == self.hints.plan_choice {
                format!(
                    "  {} {}",
                    painter.paint(Color::Leaf, "❯"),
                    painter.bold(Some(Color::Leaf), &text)
                )
            } else {
                format!("    {text}")
            });
        }
        lines
    }

    /// Keys for the list under a plan; false when the list is not shown or the key types text.
    pub(super) fn answer_plan(&mut self, key: &KeyEvent) -> bool {
        if !self.plan_offered() {
            return false;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let count = PLAN_CHOICES.len();
        let (_, mode) = PLAN_CHOICES[self.hints.plan_choice.min(count - 1)];
        match key.code {
            KeyCode::Up => self.hints.plan_choice = (self.hints.plan_choice + count - 1) % count,
            KeyCode::Down => self.hints.plan_choice = (self.hints.plan_choice + 1) % count,
            KeyCode::Enter if key.modifiers.is_empty() => match mode {
                Some(mode) => self.carry_out_plan(mode, None),
                None => self.keep_planning(),
            },
            KeyCode::Esc => self.keep_planning(),
            KeyCode::Char('g') if control => {
                if let Some(plan) = self.last_answer()
                    && let Some(edited) = super::external::edit_text(self, &plan)
                {
                    self.carry_out_plan(mode.unwrap_or("auto-edit"), Some(edited));
                }
            }
            _ => return false,
        }
        if !self.hints.plan_offer {
            self.hints.plan_choice = 0;
        }
        true
    }

    /// The text of the model's last answer: the plan.
    fn last_answer(&self) -> Option<String> {
        let history = &self.session.as_ref()?.agent.history;
        let message = history
            .iter()
            .rev()
            .find(|message| message.role == Role::Assistant)?;
        Some(wick_wire::joined_text(&message.content)).filter(|text| !text.trim().is_empty())
    }

    /// Shift+Tab: ask → auto-edit → plan → yolo → ask. Only the footer and the prompt's color
    /// change, so pressing it a few times leaves nothing in the scrollback.
    pub(super) fn cycle_mode(&mut self) {
        let position = CYCLE.iter().position(|mode| *mode == self.modes.current);
        let next = position.map_or(CYCLE[0], |index| CYCLE[(index + 1) % CYCLE.len()]);
        self.switch_mode(next.to_owned(), false);
    }

    /// Switches the agent to `mode` and says so.
    pub(super) fn set_mode(&mut self, mode: String) {
        self.switch_mode(mode, true);
    }

    /// Switches the agent to `mode`; going into plan remembers the mode to go back to. While a
    /// turn runs, the turn picks the mode up before its next call.
    fn switch_mode(&mut self, mode: String, announce: bool) {
        let Some(parsed) = Mode::parse(&mode) else {
            return;
        };
        match self.session.as_mut() {
            Some(session) => session.agent.permissions.mode = parsed,
            None if self.turn.started.is_none() => {
                self.say("wait for the turn to end");
                return;
            }
            None if self.modes.after_review.is_some() => self.modes.after_review = Some(parsed),
            None => {
                if let Ok(mut requested) = self.modes.requested.lock() {
                    *requested = Some(parsed);
                }
            }
        }
        if parsed == Mode::Plan && self.modes.current != "plan" {
            self.modes.before_plan = std::mem::replace(&mut self.modes.current, mode);
        } else {
            self.modes.current = mode;
        }
        if !announce {
            return;
        }
        if parsed == Mode::Plan {
            self.say(
                "plan mode: wick reads and plans, changes nothing · /plan or Shift+Tab leaves it",
            );
        } else {
            self.say(&format!("mode is now {}", self.modes.current));
        }
    }

    /// A mode picked late in a turn that made no call after it holds from now on.
    pub(super) fn apply_requested_mode(&mut self) {
        let requested = self
            .modes
            .requested
            .lock()
            .ok()
            .and_then(|mut requested| requested.take());
        if let (Some(mode), Some(session)) = (requested, self.session.as_mut()) {
            session.agent.permissions.mode = mode;
        }
    }

    /// The note to put before the prompt when the model does not yet know the current mode.
    pub(super) fn mode_note(&self, history: &[Message]) -> Option<&'static str> {
        let planning = self.modes.current == "plan";
        (planning != plan_told(history)).then_some(if planning { PLAN_ON } else { PLAN_OFF })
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
    fn a_plan_is_carried_out_in_a_mode_that_may_change_files() {
        let modes: Vec<_> = PLAN_CHOICES.iter().map(|(_, mode)| *mode).collect();
        assert_eq!(modes, [Some("auto-edit"), Some("ask"), None]);
        assert_eq!(color("yolo"), Color::Rose);
        assert_eq!(color("ask"), Color::Moss);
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
