//! The list that opens above the input while a `/` command is typed: commands and skills whose
//! names start with the typed text, ↑ ↓ to pick, Tab to complete, Enter to run, Esc to close.

use crossterm::event::{KeyCode, KeyEvent};
use wick_tools::{Skill, SkillKind};

use super::Interface;

/// The `/` commands with their arguments and what they do; `/help` prints the same list.
pub const COMMANDS: &[(&str, &str)] = &[
    ("/new", "start a new conversation"),
    (
        "/resume [N]",
        "list earlier conversations here, or continue number N",
    ),
    (
        "/undo [N]",
        "take back the last turn, or N turns: messages and file changes",
    ),
    (
        "/compact",
        "fold older turns: keep the words, drop tool output",
    ),
    (
        "/compact summary",
        "let the model summarize the conversation instead",
    ),
    (
        "/model [NAME]",
        "list the server's models, or switch to NAME or a number",
    ),
    ("/plan", "plan without changing anything; again to go back"),
    (
        "/effort [LEVEL]",
        "how hard the model thinks: low, medium, high, off or default",
    ),
    (
        "/status",
        "model, mode, effort, tokens, cost and the session file",
    ),
    (
        "/skills",
        "the skills and commands found here and in your home folder",
    ),
    (
        "/remote [off]",
        "drive this session from Telegram; off stops it",
    ),
    ("/help", "keys and commands"),
    ("/quit", "leave (Ctrl+D also works)"),
];
const SHOWN: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    pub hint: String,
}

impl Interface {
    /// What the list shows now: empty unless the input is one `/word` and the list is open.
    pub(super) fn choices(&self) -> Vec<Choice> {
        let typed = self.editor.text();
        if !typed.starts_with('/')
            || typed.contains(char::is_whitespace)
            || self.completion_closed_at.as_deref() == Some(typed.as_str())
        {
            return Vec::new();
        }
        let commands = COMMANDS.iter().map(|(usage, hint)| Choice {
            name: usage.split(' ').next().unwrap_or(usage).to_owned(),
            hint: (*hint).to_owned(),
        });
        let skills = self
            .skills
            .list
            .iter()
            .filter(|skill| skill.user_invocable)
            .map(|skill| Choice {
                name: format!("/{}", skill.name),
                hint: skill_hint(skill),
            });
        let mut seen = Vec::new();
        commands
            .chain(skills)
            .filter(|choice| choice.name.starts_with(&typed))
            .filter(|choice| {
                let new = !seen.contains(&choice.name);
                seen.push(choice.name.clone());
                new
            })
            .take(SHOWN)
            .collect()
    }

    /// Keys while the list is open; false when the key is not for the list.
    pub(super) fn complete(&mut self, key: &KeyEvent) -> bool {
        let choices = self.choices();
        if choices.is_empty() {
            return false;
        }
        let selected = self.completion_index.min(choices.len() - 1);
        match key.code {
            KeyCode::Up => {
                self.completion_index = selected.checked_sub(1).unwrap_or(choices.len() - 1);
            }
            KeyCode::Down => self.completion_index = (selected + 1) % choices.len(),
            KeyCode::Tab => self.take_choice(&choices[selected].name, " "),
            KeyCode::Enter => {
                self.take_choice(&choices[selected].name, "");
                self.submit();
            }
            KeyCode::Esc => self.completion_closed_at = Some(self.editor.text()),
            _ => return false,
        }
        true
    }

    fn take_choice(&mut self, name: &str, after: &str) {
        self.editor.clear();
        self.editor.insert(&format!("{name}{after}"));
        self.completion_index = 0;
    }
}

fn skill_hint(skill: &Skill) -> String {
    let kind = match skill.kind {
        SkillKind::Skill => "skill",
        SkillKind::Command => "command",
    };
    match &skill.argument_hint {
        Some(hint) => format!("{kind} {hint} · {}", first_line(&skill.description)),
        None => format!("{kind} · {}", first_line(&skill.description)),
    }
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() > 60 {
        line.chars().take(59).collect::<String>() + "…"
    } else {
        line.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use wick_tools::Scope;

    use super::*;

    #[test]
    fn commands_show_their_argument_hint() {
        let mut command = Skill {
            name: "git:push".into(),
            description: "Push the branch\nand more".into(),
            location: PathBuf::from("/p/.claude/commands/git/push.md"),
            scope: Scope::Project,
            kind: SkillKind::Command,
            model_invocable: false,
            user_invocable: true,
            allowed_tools: Vec::new(),
            argument_hint: Some("[remote]".into()),
        };
        assert_eq!(skill_hint(&command), "command [remote] · Push the branch");
        command.kind = SkillKind::Skill;
        command.argument_hint = None;
        assert_eq!(skill_hint(&command), "skill · Push the branch");
    }
}
