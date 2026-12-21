//! `/rewind` and Esc Esc on an empty input: the earlier prompts in the list under the input,
//! newest first, then what goes back to before the picked one: the code, the conversation or
//! both.

use crossterm::event::{KeyCode, KeyEvent};

use super::Interface;
use super::completion::Choice;
use super::state::Arguments;
use super::undo::{self, Confirm};
use crate::style::{Color, Painter};

pub const COMMAND: &str = "/rewind";
const PROMPT_WIDTH: usize = 50;

/// What a rewind brings back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Both,
    Conversation,
    Code,
    Cancel,
}

impl Scope {
    fn label(self) -> &'static str {
        match self {
            Self::Both => "code and conversation",
            Self::Conversation => "conversation only",
            Self::Code => "code only",
            Self::Cancel => "cancel",
        }
    }

    fn parse(word: &str) -> Option<Self> {
        match word {
            "both" => Some(Self::Both),
            "conversation" => Some(Self::Conversation),
            "code" => Some(Self::Code),
            _ => None,
        }
    }
}

/// The second list: how many turns go back, the scopes offered and the one picked.
pub struct Picking {
    pub turns: usize,
    pub scopes: Vec<Scope>,
    pub index: usize,
}

/// The scopes offered: the code ones only when the files were saved and something changed.
pub fn scopes(has_files: bool) -> Vec<Scope> {
    if has_files {
        vec![Scope::Both, Scope::Conversation, Scope::Code, Scope::Cancel]
    } else {
        vec![Scope::Conversation, Scope::Cancel]
    }
}

/// Puts `/rewind ` in the input and lists the prompts to go back to.
pub fn open_list(interface: &mut Interface) {
    let Some(session) = interface.session.as_ref() else {
        interface.say("wait for the turn to end");
        return;
    };
    let turns = session.checkpoints.turns();
    let mut choices: Vec<Choice> = turns
        .iter()
        .map(|turn| Choice {
            name: turn.turns.to_string(),
            hint: row_hint(
                turn.started.map(crate::clock::ago),
                &interface.prompt_at(turn.keep).unwrap_or_default(),
                turn.files,
            ),
        })
        .collect();
    if choices.is_empty() {
        choices.push(Choice {
            name: String::new(),
            hint: "nothing to rewind in this conversation".into(),
        });
    }
    let command = format!("{COMMAND} ");
    if interface.editor.text() != command {
        interface.editor.clear();
        interface.editor.insert(&command);
    }
    interface.completion.closed_at = None;
    interface.completion.index = 0;
    interface.completion.arguments = Some(Arguments {
        command: COMMAND,
        choices,
        searched: Vec::new(),
    });
}

/// One row of the list: `3 min ago · fix the tests · 2 files`.
fn row_hint(when: Option<String>, prompt: &str, files: Option<usize>) -> String {
    let prompt = crate::text::first_line(&prompt.replace('\n', " "), PROMPT_WIDTH);
    let files = match files {
        Some(0) => Some("no files".to_owned()),
        Some(count) => Some(undo::files(count)),
        None => None,
    };
    when.into_iter()
        .chain(std::iter::once(prompt))
        .chain(files)
        .collect::<Vec<_>>()
        .join(" · ")
}

/// `/rewind [N [both|conversation|code]]`: the list, the choice for turn N, or the rewind.
pub fn command(interface: &mut Interface, rest: Option<&str>) {
    let mut words = rest.unwrap_or_default().split_whitespace();
    let Some(turns) = words.next() else {
        open_list(interface);
        return;
    };
    let Ok(turns) = turns.parse::<usize>() else {
        interface.say("/rewind N goes back to before the Nth prompt from the end");
        return;
    };
    interface.completion.arguments = None;
    let Some(has_files) = undo::describe(interface, turns, "rewind") else {
        return;
    };
    let scopes = scopes(has_files);
    match words.next().map(Scope::parse) {
        Some(Some(scope)) if scopes.contains(&scope) => apply(interface, turns, scope),
        Some(_) => interface.say("say both, conversation or code; code only when files changed"),
        None => {
            interface.confirm = Some(Confirm::Rewind(Picking {
                turns,
                scopes,
                index: 0,
            }));
        }
    }
}

/// Keys while the scopes are listed: ↑ ↓ to pick, Enter to do it, a digit for its row, Esc to
/// leave everything as it was.
pub fn answer(interface: &mut Interface, mut picking: Picking, key: &KeyEvent) {
    let count = picking.scopes.len();
    let picked = match key.code {
        KeyCode::Up => {
            picking.index = picking.index.checked_sub(1).unwrap_or(count - 1);
            None
        }
        KeyCode::Down | KeyCode::Tab => {
            picking.index = (picking.index + 1) % count;
            None
        }
        KeyCode::Enter => picking.scopes.get(picking.index).copied(),
        KeyCode::Char(digit @ '1'..='9') => {
            let row = digit as usize - '1' as usize;
            picking.scopes.get(row).copied()
        }
        _ => Some(Scope::Cancel),
    };
    match picked {
        Some(scope) => apply(interface, picking.turns, scope),
        None => interface.confirm = Some(Confirm::Rewind(picking)),
    }
}

fn apply(interface: &mut Interface, turns: usize, scope: Scope) {
    match scope {
        Scope::Both => undo::take_back(interface, turns),
        Scope::Conversation => conversation_only(interface, turns),
        Scope::Code => code_only(interface, turns),
        Scope::Cancel => interface.say("left as it was"),
    }
    interface.editor_after_rewind();
}

fn conversation_only(interface: &mut Interface, turns: usize) {
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some(plan) = session.checkpoints.plan(turns) else {
        return;
    };
    session.checkpoints.forget(plan.turns);
    undo::rewind_conversation(interface, plan.keep);
    interface.say("conversation rewound · the files stay as they are");
    interface.finished.push(String::new());
}

fn code_only(interface: &mut Interface, turns: usize) {
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some(plan) = session.checkpoints.restore_files(turns) else {
        return;
    };
    session.save_checkpoints();
    interface.say(&format!(
        "{} restored · the conversation stays",
        undo::files(plan.files.len())
    ));
    interface.finished.push(String::new());
}

/// The scopes under the conversation, the picked one marked.
pub fn lines(painter: Painter, picking: &Picking) -> Vec<String> {
    let mut lines = vec![crate::render::question_line(
        painter,
        "rewind what?",
        "↑ ↓ Enter · esc leaves it",
    )];
    for (index, scope) in picking.scopes.iter().enumerate() {
        let label = format!("{} {}", index + 1, scope.label());
        lines.push(if index == picking.index {
            format!(
                "{} {}",
                painter.paint(Color::Leaf, "›"),
                painter.bold(Some(Color::Leaf), &label)
            )
        } else {
            format!("  {label}")
        });
    }
    lines
}

impl Interface {
    /// After a rewind the input holds the prompt put back, or nothing if `/rewind` was typed.
    fn editor_after_rewind(&mut self) {
        if self.editor.text().starts_with(COMMAND) {
            self.editor.clear();
        }
        self.completion.arguments = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_reads_age_prompt_and_files() {
        assert_eq!(
            row_hint(Some("3 min ago".into()), "fix the tests\nplease", Some(2)),
            "3 min ago · fix the tests please · 2 files"
        );
        assert_eq!(row_hint(None, "hi", None), "hi");
        assert_eq!(row_hint(None, "hi", Some(0)), "hi · no files");
    }

    #[test]
    fn code_rows_are_offered_only_when_files_changed() {
        assert_eq!(scopes(false), [Scope::Conversation, Scope::Cancel]);
        assert_eq!(scopes(true).len(), 4);
        assert_eq!(Scope::parse("code"), Some(Scope::Code));
        assert_eq!(Scope::parse("all"), None);
    }
}
