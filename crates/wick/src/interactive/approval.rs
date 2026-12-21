//! A question before a call: what it would do, and a list of answers that each say what they
//! allow. Arrows and Enter, a digit, or the old letters pick one.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use wick_agent::bus::Answer;

use super::preview::Preview;
use super::screen::{terminal_height, terminal_width};
use super::{Approval, Interface};
use crate::render;
use crate::style::{Color, Painter};

const AUTO_EDIT: &str = "auto-edit";

/// One answer in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Yes,
    /// Like this call, for the rest of the session.
    Always,
    /// Like this call, saved for this project.
    InProject,
    /// Yes, and edits run without asking from now on.
    AutoEdit,
    /// No, and the next line typed tells the model why.
    No,
}

/// The answers a question offers: "always" only when a rule can spare it, and the switch to
/// auto-edit only for an edit asked in `ask` mode.
pub fn choices(tool: &str, preview: &Preview, mode: &str) -> Vec<Choice> {
    let mut list = vec![Choice::Yes];
    if preview.always.is_some() {
        list.extend([Choice::Always, Choice::InProject]);
    }
    if matches!(tool, "edit" | "write") && mode == "ask" {
        list.push(Choice::AutoEdit);
    }
    list.push(Choice::No);
    list
}

fn key_of(choice: Choice) -> &'static str {
    match choice {
        Choice::Yes => "y",
        Choice::Always => "a",
        Choice::InProject => "p",
        Choice::AutoEdit => "⇧tab",
        Choice::No => "n",
    }
}

/// What the answer does, the scope of "always" spelled out.
pub fn label(choice: Choice, preview: &Preview) -> String {
    let scope = preview.always.as_deref().map_or_else(String::new, scope_of);
    let changes = scope.starts_with("edits ") || scope.starts_with("writes ");
    match choice {
        Choice::Yes => "yes".into(),
        Choice::Always if changes => format!("yes, and allow {scope} this session"),
        Choice::Always => format!("yes, and don't ask again for {scope} this session"),
        Choice::InProject => format!("yes, and always allow {scope} in this project"),
        Choice::AutoEdit => "yes, and switch to auto-edit".into(),
        Choice::No => "no, and tell wick why".into(),
    }
}

/// What a rule covers in words: `bash(npm run *)` as `` `npm run *` ``, `edit(src/a.rs)` as
/// "edits to src/a.rs", `web_fetch(domain:docs.rs)` as "docs.rs".
fn scope_of(rule: &str) -> String {
    let (tool, pattern) = rule
        .split_once('(')
        .map_or((rule, None), |(tool, rest)| (tool, rest.strip_suffix(')')));
    match (tool, pattern) {
        ("bash", Some(command)) => format!("`{command}`"),
        ("edit", Some(path)) => format!("edits to {path}"),
        ("write", Some(path)) => format!("writes to {path}"),
        (_, Some(pattern)) => pattern
            .strip_prefix("domain:")
            .unwrap_or(pattern)
            .to_owned(),
        (_, None) => tool.to_owned(),
    }
}

/// The call waiting for an answer, what it would change, the question and the answers.
pub fn lines(interface: &Interface, approval: &Approval) -> Vec<String> {
    let painter = interface.painter;
    let call = render::tool_line(painter, &approval.tool, &approval.summary);
    let cut = super::screen::visible_width(&call) >= terminal_width();
    let mut lines = vec![call];
    if approval.preview.unsandboxed
        && let Some(reason) = &interface.hints.sandbox_reason
    {
        lines.extend(super::preview::sandbox_lines(painter, reason));
    }
    lines.extend(super::preview::question_lines(
        painter,
        &approval.preview.body,
        cut,
        terminal_height(),
    ));
    if approval.asking_reason {
        let question = "why not? Enter sends it to the model · Esc stops the turn";
        lines.push(render::notice_line(painter, question));
        return lines;
    }
    let keys = "↑↓ Enter, a digit or a key · Esc stops the turn";
    lines.push(render::question_line(
        painter,
        approval.preview.question,
        keys,
    ));
    let list = choices(&approval.tool, &approval.preview, &interface.modes.current);
    let selected = approval.selected.min(list.len().saturating_sub(1));
    for (index, choice) in list.iter().enumerate() {
        let text = format!("{} {}", index + 1, label(*choice, &approval.preview));
        lines.push(row(painter, &text, key_of(*choice), index == selected));
    }
    lines
}

fn row(painter: Painter, text: &str, key: &str, selected: bool) -> String {
    let key = painter.paint(Color::Dim, &format!("({key})"));
    if selected {
        format!(
            "  {} {} {key}",
            painter.paint(Color::Leaf, "›"),
            painter.bold(Some(Color::Leaf), text)
        )
    } else {
        format!("    {text} {key}")
    }
}

/// What a key does to the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Pick(Choice),
    Move(isize),
    Nothing,
}

fn action(key: &KeyEvent, list: &[Choice], selected: usize) -> Action {
    let offered = |choice: Choice| {
        if list.contains(&choice) {
            Action::Pick(choice)
        } else {
            Action::Nothing
        }
    };
    match key.code {
        KeyCode::Up => Action::Move(-1),
        KeyCode::Down | KeyCode::Tab => Action::Move(1),
        KeyCode::Enter => list
            .get(selected)
            .map_or(Action::Nothing, |choice| Action::Pick(*choice)),
        KeyCode::BackTab => Action::Pick(Choice::AutoEdit),
        KeyCode::Char(digit @ '1'..='9') => {
            let index = usize::from(digit as u8 - b'1');
            list.get(index)
                .map_or(Action::Nothing, |choice| Action::Pick(*choice))
        }
        KeyCode::Char('y' | 'Y') => Action::Pick(Choice::Yes),
        KeyCode::Char('a' | 'A') => offered(Choice::Always),
        KeyCode::Char('p' | 'P') => offered(Choice::InProject),
        KeyCode::Char('n' | 'N') => Action::Pick(Choice::No),
        _ => Action::Nothing,
    }
}

/// Keys for a pending approval; false when no question waits.
pub fn answer_question(interface: &mut Interface, key: &KeyEvent) -> bool {
    let Some(approval) = &mut interface.approval else {
        return false;
    };
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    if key.code == KeyCode::Esc || (control && key.code == KeyCode::Char('c')) {
        interface.editor.clear();
        interface.interrupt();
        return true;
    }
    if approval.asking_reason {
        if key.code == KeyCode::Enter {
            let reason = interface.editor.submit();
            interface.answer(Answer::No { reason });
            return true;
        }
        return false;
    }
    let list = choices(&approval.tool, &approval.preview, &interface.modes.current);
    match action(key, &list, approval.selected) {
        Action::Move(step) => {
            let count = list.len().cast_signed();
            let next = (approval.selected.cast_signed() + step).rem_euclid(count);
            approval.selected = next.cast_unsigned();
        }
        Action::Pick(choice) => pick(interface, choice),
        Action::Nothing => {}
    }
    true
}

fn pick(interface: &mut Interface, choice: Choice) {
    match choice {
        Choice::Yes => interface.answer(Answer::Yes),
        Choice::Always => interface.answer(Answer::Always),
        Choice::InProject => interface.answer(Answer::AlwaysInProject),
        Choice::AutoEdit => {
            interface.answer(Answer::Yes);
            interface.set_mode(AUTO_EDIT.to_owned());
        }
        Choice::No => {
            if let Some(approval) = &mut interface.approval {
                approval.asking_reason = true;
            }
            interface.editor.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use crossterm::event::KeyEventKind;
    use serde_json::json;
    use wick_tools::ToolContext;

    use super::*;

    fn preview(tool: &str, arguments: &serde_json::Value) -> Preview {
        let root = std::env::temp_dir().join("wick-approval-test");
        let tools = ToolContext::new(root.clone(), root.join("spill"));
        super::super::preview::of(tool, arguments, &tools)
    }

    fn labels(tool: &str, arguments: &serde_json::Value, mode: &str) -> Vec<String> {
        let preview = preview(tool, arguments);
        choices(tool, &preview, mode)
            .into_iter()
            .map(|choice| label(choice, &preview))
            .collect()
    }

    #[test]
    fn a_command_names_the_prefix_always_covers() {
        assert_eq!(
            labels("bash", &json!({"command": "npm run build"}), "ask"),
            [
                "yes",
                "yes, and don't ask again for `npm run *` this session",
                "yes, and always allow `npm run *` in this project",
                "no, and tell wick why",
            ]
        );
        let unsandboxed = json!({"command": "make", "unsandboxed": true});
        assert_eq!(
            labels("bash", &unsandboxed, "ask"),
            ["yes", "no, and tell wick why"]
        );
    }

    #[test]
    fn an_edit_names_its_file_and_offers_auto_edit_in_ask_mode() {
        let edit = json!({"path": "src/main.rs", "old": "a", "new": "b"});
        let shown = labels("edit", &edit, "ask");
        assert_eq!(shown[1], "yes, and allow edits to src/main.rs this session");
        assert_eq!(shown[3], "yes, and switch to auto-edit");
        assert_eq!(labels("edit", &edit, "auto-edit").len(), 4);
        let fetch = labels("web_fetch", &json!({"url": "https://docs.rs/x"}), "ask");
        assert_eq!(
            fetch[1],
            "yes, and don't ask again for docs.rs this session"
        );
    }

    #[test]
    fn digits_letters_and_arrows_pick_from_the_list() {
        let key = |code| KeyEvent::new_with_kind(code, KeyModifiers::NONE, KeyEventKind::Press);
        let list = [Choice::Yes, Choice::Always, Choice::InProject, Choice::No];
        assert_eq!(
            action(&key(KeyCode::Char('3')), &list, 0),
            Action::Pick(Choice::InProject)
        );
        assert_eq!(action(&key(KeyCode::Char('7')), &list, 0), Action::Nothing);
        assert_eq!(
            action(&key(KeyCode::Char('p')), &list, 0),
            Action::Pick(Choice::InProject)
        );
        assert_eq!(
            action(&key(KeyCode::Enter), &list, 1),
            Action::Pick(Choice::Always)
        );
        assert_eq!(action(&key(KeyCode::Up), &list, 1), Action::Move(-1));
        let unsandboxed = [Choice::Yes, Choice::No];
        assert_eq!(
            action(&key(KeyCode::Char('a')), &unsandboxed, 0),
            Action::Nothing
        );
    }
}
