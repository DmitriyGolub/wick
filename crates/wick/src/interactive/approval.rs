//! A question before a call: what it would do, and a list of answers that each say what they
//! allow. Arrows and Enter, a digit, or the old letters pick one.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use wick_agent::bus::Answer;

use super::preview::{Body, Preview};
use super::screen::{terminal_height, terminal_width};
use super::{Approval, Interface};
use crate::style::{Color, Painter};

const AUTO_EDIT: &str = "auto-edit";
/// What `crate::diff` puts before each line; the box has its own border.
const DIFF_STEM: &str = "│ ";
/// Rows the box, the question and the answers take around a diff.
const ROWS_AROUND: usize = 16;
const MOST_DIFF_LINES: usize = 20;
/// Rows a dialog leaves to other things: its two borders, the mode under it and one spare.
const BOX_ROWS_OUTSIDE: usize = 4;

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

/// What the answer does, the scope of "always" spelled out.
pub fn label(choice: Choice, preview: &Preview) -> String {
    let scope = preview.always.as_deref().map_or_else(String::new, scope_of);
    let changes = scope.starts_with("edits ") || scope.starts_with("writes ");
    match choice {
        Choice::Yes => "Yes".into(),
        Choice::Always if changes => format!("Yes, and allow {scope} this session"),
        Choice::Always => format!("Yes, and don't ask again for {scope} this session"),
        Choice::InProject => format!("Yes, and always allow {scope} in this project"),
        Choice::AutoEdit => {
            "Yes, and allow all edits for the rest of the session (auto-edit)".into()
        }
        Choice::No => "No, and tell wick what to do differently".into(),
    }
}

/// The answer in a few words, for a terminal too short for the whole list.
fn short_label(choice: Choice) -> &'static str {
    match choice {
        Choice::Yes => "Yes",
        Choice::Always => "Yes, this session",
        Choice::InProject => "Yes, always in this project",
        Choice::AutoEdit => "Yes, and auto-edit",
        Choice::No => "No, and say why",
    }
}

/// What a rule covers in words: `bash(npm run *)` as `` `npm run *` ``, `edit(src/a.rs)` as
/// "edits to src/a.rs", `web_fetch(domain:docs.rs)` as "docs.rs".
fn scope_of(rules: &str) -> String {
    rules
        .lines()
        .map(scope_of_one)
        .collect::<Vec<_>>()
        .join(" and ")
}

fn scope_of_one(rule: &str) -> String {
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

/// The dialog that stands in for the input while a call waits: a box titled by the kind of
/// call, what it would do, the question and the answers; and the row the cursor goes to.
pub fn dialog(interface: &Interface, approval: &Approval) -> (Vec<String>, usize) {
    let painter = interface.painter;
    let width = terminal_width().saturating_sub(1).max(24);
    let inner = width - 5;
    let call = call_lines(interface, approval, inner);
    let mut question = Question::default();
    if approval.asking_reason {
        let reason = "Why not? Type it below; Enter sends it to the model · Esc stops the turn";
        let wrapped = joined_parts(&reason.split(" · ").collect::<Vec<_>>(), inner);
        question.heading = wrapped
            .iter()
            .map(|line| painter.paint(Color::Amber, line))
            .collect();
    } else {
        question.heading = vec![painter.bold(None, "Do you want to proceed?")];
        let list = choices(&approval.tool, &approval.preview, &interface.modes.current);
        let selected = approval.selected.min(list.len().saturating_sub(1));
        let rows: usize = list
            .iter()
            .map(|choice| numbered(1, &label(*choice, &approval.preview), inner).len())
            .sum();
        let short = rows + 3 > terminal_height().saturating_sub(BOX_ROWS_OUTSIDE);
        for (index, choice) in list.iter().enumerate() {
            if index == selected {
                question.selected = question.choices.len();
            }
            let text = if short {
                short_label(*choice).to_owned()
            } else {
                label(*choice, &approval.preview)
            };
            for (part, line) in numbered(index + 1, &text, inner).iter().enumerate() {
                question
                    .choices
                    .push(row(painter, line, index == selected, part == 0));
            }
        }
        let count = format!("↑↓ Enter or 1-{}", list.len());
        let keys = joined_parts(&[&count, "y a p n", "Esc: no, and stop the turn"], inner);
        question.keys = keys
            .iter()
            .map(|line| painter.paint(Color::Dim, line))
            .collect();
    }
    let room = terminal_height().saturating_sub(BOX_ROWS_OUTSIDE);
    let (body, selected_row) = question.under(painter, call, room);
    let lines = boxed(painter, &approval.preview.title, &body, width);
    (lines, selected_row + 1)
}

/// The question part of the dialog; `selected` is the first row of the chosen answer.
#[derive(Default)]
struct Question {
    heading: Vec<String>,
    choices: Vec<String>,
    selected: usize,
    keys: Vec<String>,
}

impl Question {
    /// `call` and the question in at most `room` rows, and the row of the chosen answer. On a
    /// short terminal the blank lines go first, then the call is cut, then the key hint.
    fn under(self, painter: Painter, mut call: Vec<String>, room: usize) -> (Vec<String>, usize) {
        let answers = self.heading.len() + self.choices.len();
        let spaced = call.len() + answers + self.keys.len() + 2 <= room;
        let gaps = if spaced { 2 } else { 0 };
        let keys = if answers + gaps + 1 + self.keys.len() <= room {
            self.keys
        } else {
            Vec::new()
        };
        let call_room = room.saturating_sub(answers + gaps + keys.len()).max(1);
        if call.len() > call_room && call_room == 1 {
            call.truncate(1);
        } else if call.len() > call_room {
            let left_out = call.len() + 1 - call_room;
            call.truncate(call_room - 1);
            let more = format!("… {left_out} more lines");
            call.push(painter.paint(Color::Dim, &more));
        }
        let mut body = call;
        if spaced {
            body.push(String::new());
        }
        let selected_row = body.len() + self.heading.len() + self.selected;
        body.extend(self.heading);
        body.extend(self.choices);
        if spaced && !keys.is_empty() {
            body.push(String::new());
        }
        body.extend(keys);
        (body, selected_row)
    }
}

/// What the call would do: the command once, the file and its diff, the page or the prompt;
/// then why, dim.
fn call_lines(interface: &Interface, approval: &Approval, inner: usize) -> Vec<String> {
    let painter = interface.painter;
    let wrapped = |text: &str| -> Vec<String> {
        text.lines()
            .flat_map(|line| crate::markdown::wrap_plain(&line.replace('\t', "    "), inner))
            .collect()
    };
    let mut lines = Vec::new();
    match &approval.preview.body {
        Body::Whole(text) => lines.extend(wrapped(text)),
        Body::Diff(rows, language) => {
            lines.push(painter.bold(None, &approval.summary));
            let room = terminal_height()
                .saturating_sub(ROWS_AROUND)
                .clamp(3, MOST_DIFF_LINES);
            let stem = painter.paint(Color::Stem, DIFF_STEM);
            lines.extend(
                crate::diff::render(painter, rows, room, *language)
                    .into_iter()
                    .map(|line| {
                        line.strip_prefix(&stem)
                            .map_or_else(|| line.clone(), str::to_owned)
                    }),
            );
        }
        Body::Note(text) => {
            lines.extend(wrapped(&approval.summary));
            let note = wrapped(text);
            lines.extend(note.iter().map(|line| painter.paint(Color::Dim, line)));
        }
        Body::Nothing => lines.extend(wrapped(&approval.summary)),
    }
    let sandbox = approval
        .preview
        .unsandboxed
        .then_some(interface.hints.sandbox_reason.as_ref())
        .flatten()
        .map(|reason| format!("blocked in the sandbox: {reason}"));
    for why in sandbox.iter().chain(&approval.preview.reason) {
        let why = wrapped(why);
        lines.extend(why.iter().map(|line| painter.paint(Color::Dim, line)));
    }
    lines
}

/// `body` in a box with rounded corners and a dim border, `title` in the top edge.
fn boxed(painter: Painter, title: &str, body: &[String], width: usize) -> Vec<String> {
    let inner = width - 4;
    let border = |text: &str| painter.paint(Color::Stem, text);
    let title = super::screen::fit(title, width.saturating_sub(6));
    let rest = width.saturating_sub(super::screen::visible_width(&title) + 5);
    let mut lines = vec![format!(
        "{} {} {}",
        border("╭─"),
        painter.bold(Some(Color::Amber), &title),
        border(&format!("{}╮", "─".repeat(rest)))
    )];
    for line in body {
        let fitted = fit_in_box(line, inner);
        let pad = inner.saturating_sub(super::screen::visible_width(&fitted));
        lines.push(format!(
            "{} {fitted}{} {}",
            border("│"),
            " ".repeat(pad),
            border("│")
        ));
    }
    lines.push(border(&format!("╰{}╯", "─".repeat(width - 2))));
    lines
}

/// `line` cut to `inner` columns; a cut that only drops padding, as a diff row has, leaves no `…`.
fn fit_in_box(line: &str, inner: usize) -> String {
    let fitted = super::screen::fit(line, inner);
    let overflow_is_blank = super::screen::visible_width(line) >= inner
        && visible_text(line)
            .chars()
            .skip(inner.saturating_sub(1))
            .all(char::is_whitespace);
    match fitted.rfind('…') {
        Some(at) if overflow_is_blank => {
            format!("{} {}", &fitted[..at], &fitted[at + '…'.len_utf8()..])
        }
        _ => fitted,
    }
}

/// The characters of `line` without its colour codes.
fn visible_text(line: &str) -> String {
    let mut text = String::new();
    let mut in_escape = false;
    for character in line.chars() {
        match character {
            '\x1b' => in_escape = true,
            _ if in_escape => in_escape = !character.is_ascii_alphabetic(),
            _ => text.push(character),
        }
    }
    text
}

/// An answer as `2. text`, wrapped to `inner` columns after the two the marker takes, the
/// lines after the first indented under the text.
fn numbered(number: usize, text: &str, inner: usize) -> Vec<String> {
    let lead = format!("{number}. ");
    let indent = " ".repeat(lead.len());
    let room = inner.saturating_sub(2 + lead.len()).max(8);
    crate::markdown::wrap_plain(text, room)
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let start = if index == 0 { &lead } else { &indent };
            format!("{start}{line}")
        })
        .collect()
}

/// Parts joined by ` · ` into lines of at most `inner` columns, a part that does not fit
/// starting a new line; a part longer than a line is wrapped on its own.
fn joined_parts(parts: &[&str], inner: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for part in parts {
        let width = super::screen::visible_width(part);
        match lines.last_mut() {
            Some(line) if super::screen::visible_width(line) + 3 + width <= inner => {
                line.push_str(" · ");
                line.push_str(part);
            }
            _ if width > inner => lines.extend(crate::markdown::wrap_plain(part, inner)),
            _ => lines.push((*part).to_owned()),
        }
    }
    lines
}

/// A row of an answer: the chosen one bold, with the pointer on its first row only.
fn row(painter: Painter, text: &str, selected: bool, first: bool) -> String {
    match (selected, first) {
        (true, true) => format!(
            "{} {}",
            painter.paint(Color::Leaf, "❯"),
            painter.bold(Some(Color::Leaf), text)
        ),
        (true, false) => format!("  {}", painter.bold(Some(Color::Leaf), text)),
        (false, _) => format!("  {text}"),
    }
}

/// The line a question leaves in the transcript once answered.
pub fn settled(painter: Painter, approval: &Approval, answer: &Answer) -> String {
    let call = format!("{} {}", approval.tool, approval.summary.replace('\n', " "));
    let text = match answer {
        Answer::No { reason } if reason.trim().is_empty() => format!("✗ declined · {call}"),
        Answer::No { reason } => format!("✗ declined · {call} · {}", reason.trim()),
        Answer::Always => format!("✓ allowed this session · {call}"),
        Answer::AlwaysInProject => format!("✓ allowed in this project · {call}"),
        Answer::Yes => format!("✓ allowed · {call}"),
    };
    let fitted = super::screen::fit(&text, terminal_width().saturating_sub(3));
    format!("  {}", painter.paint(Color::Dim, &fitted))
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
                "Yes",
                "Yes, and don't ask again for `npm run *` this session",
                "Yes, and always allow `npm run *` in this project",
                "No, and tell wick what to do differently",
            ]
        );
        let unsandboxed = json!({"command": "make", "unsandboxed": true});
        assert_eq!(
            labels("bash", &unsandboxed, "ask"),
            ["Yes", "No, and tell wick what to do differently"]
        );
    }

    #[test]
    fn an_edit_names_its_file_and_offers_auto_edit_in_ask_mode() {
        let edit = json!({"path": "src/main.rs", "old": "a", "new": "b"});
        let shown = labels("edit", &edit, "ask");
        assert_eq!(shown[1], "Yes, and allow edits to src/main.rs this session");
        assert_eq!(
            shown[3],
            "Yes, and allow all edits for the rest of the session (auto-edit)"
        );
        assert_eq!(labels("edit", &edit, "auto-edit").len(), 4);
        let fetch = labels("web_fetch", &json!({"url": "https://docs.rs/x"}), "ask");
        assert_eq!(
            fetch[1],
            "Yes, and don't ask again for docs.rs this session"
        );
    }

    #[test]
    fn long_answers_and_the_key_hint_wrap_inside_narrow_boxes() {
        let text = "Yes, and don't ask again for `npm run *` this session";
        for inner in [36, 46, 56] {
            let lines = numbered(2, text, inner);
            assert!(lines.iter().all(|line| line.chars().count() + 2 <= inner));
            assert_eq!(lines.join(" ").split_whitespace().count(), 12);
            let keys = joined_parts(
                &["↑↓ Enter or 1-4", "y a p n", "Esc: no, and stop the turn"],
                inner,
            );
            assert!(keys.iter().all(|line| line.chars().count() <= inner));
            assert!(keys.concat().contains("Esc"));
        }
        assert_eq!(numbered(1, "Yes", 46), ["1. Yes"]);
        assert_eq!(joined_parts(&["a", "b"], 40), ["a · b"]);
    }

    #[test]
    fn a_short_terminal_cuts_the_call_and_keeps_the_answers() {
        let painter = Painter::plain();
        let question = || Question {
            heading: vec!["proceed?".into()],
            choices: vec!["1. Yes".into(), "2. No".into()],
            selected: 1,
            keys: vec!["keys".into()],
        };
        let call: Vec<String> = (1..=6).map(|line| format!("line {line}")).collect();
        let (body, selected) = question().under(painter, call.clone(), 20);
        assert_eq!(body.len(), 6 + 2 + 3 + 1);
        assert_eq!(body[selected], "2. No");
        let (body, selected) = question().under(painter, call.clone(), 7);
        assert_eq!(body.len(), 7);
        assert_eq!(body[..3], ["line 1", "line 2", "… 4 more lines"]);
        assert_eq!(body[selected], "2. No");
        let (body, _) = question().under(painter, call, 4);
        assert_eq!(body, ["line 1", "proceed?", "1. Yes", "2. No"]);
    }

    #[test]
    fn padding_cut_at_the_border_leaves_no_ellipsis() {
        assert_eq!(fit_in_box("ab      ", 4), "ab  \x1b[0m");
        assert_eq!(fit_in_box("abcdef", 4), "abc…\x1b[0m");
        assert_eq!(visible_text("\x1b[1;31mred\x1b[0m"), "red");
        assert_eq!(fit_in_box("… 5 more", 20), "… 5 more\x1b[0m");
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
