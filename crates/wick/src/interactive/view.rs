//! The live area under the conversation, and the `/` commands.

use unicode_width::UnicodeWidthChar;

use super::Interface;
use super::screen::{Live, terminal_height, terminal_width};
use crate::render;
use crate::style::Color;

const PROMPT: &str = "❯ ";
const RULE: &str = "─";

pub fn live(interface: &Interface) -> Live {
    let painter = interface.painter;
    let mut lines = activity_lines(interface);
    let width = terminal_width();
    let rule = painter.paint(Color::Stem, &RULE.repeat(width.saturating_sub(1)));
    let (input, cursor_column) = input_line(interface);
    let bottom = [
        rule.clone(),
        format!("{}{input}", painter.paint(Color::Moss, PROMPT)),
        rule,
        footer(interface),
    ];
    let mut choices = choice_lines(interface);
    let room = terminal_height().saturating_sub(1 + bottom.len());
    fit_to_height(&mut lines, &mut choices, interface.completion_index, room);
    lines.extend(choices);
    let cursor_row = lines.len() + 1;
    lines.extend(bottom);
    Live {
        lines,
        cursor_row,
        cursor_column,
    }
}

/// What is happening above the input: the thought, the answer line, the running tool, queued
/// prompts, the status or a question, and news of an update.
fn activity_lines(interface: &Interface) -> Vec<String> {
    let painter = interface.painter;
    let mut lines = Vec::new();
    if let Some(thinking) = &interface.thinking {
        let last = thinking
            .tail
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let room = terminal_width().saturating_sub(4);
        let start = last.chars().count().saturating_sub(room);
        let shown: String = last.chars().skip(start).collect();
        lines.push(format!(
            "{} {}",
            painter.paint(Color::Dim, render::THOUGHT_MARK),
            painter.italic(Color::Dim, &shown)
        ));
    }
    if !interface.partial.is_empty() {
        let prefix = if interface.in_answer {
            "  ".to_owned()
        } else {
            format!("{} ", painter.paint(Color::Leaf, render::ANSWER_MARK))
        };
        lines.push(prefix + &interface.partial);
    }
    if let Some((name, summary)) = &interface.running_tool {
        lines.push(render::tool_line(painter, name, summary));
    }
    for queued in &interface.queued {
        let text = format!("queued: {}", queued.replace('\n', " ↵ "));
        lines.push(format!("  {}", painter.paint(Color::Dim, &text)));
    }
    if let Some(status) = status_line(interface) {
        lines.extend(status.split('\n').map(str::to_owned));
    }
    let width = terminal_width();
    if let Some(news) = &interface.update {
        let pad = width.saturating_sub(news.chars().count() + 2);
        lines.push(format!(
            "{}{}",
            " ".repeat(pad),
            painter.paint(Color::Amber, news)
        ));
    }
    lines
}

/// Keeps the lines above the input within `room` rows, so the live area never scrolls into the
/// scrollback: the selected choice and its neighbours first, then the newest lines above them.
fn fit_to_height(above: &mut Vec<String>, choices: &mut Vec<String>, selected: usize, room: usize) {
    let selected = selected.min(choices.len().saturating_sub(1));
    let shown = room.min(choices.len());
    let start = (selected + 1).saturating_sub(shown).min(choices.len());
    choices.drain(..start);
    choices.truncate(shown);
    let excess = above.len().saturating_sub(room - choices.len());
    above.drain(..excess);
}

/// The `/` list above the input, the picked line marked.
fn choice_lines(interface: &Interface) -> Vec<String> {
    let painter = interface.painter;
    let choices = interface.choices();
    let selected = interface
        .completion_index
        .min(choices.len().saturating_sub(1));
    let widest = choices
        .iter()
        .map(|choice| choice.name.chars().count())
        .max()
        .unwrap_or(0);
    choices
        .iter()
        .enumerate()
        .map(|(index, choice)| {
            let name = format!("{:<widest$}", choice.name);
            if index == selected {
                format!(
                    "{} {}  {}",
                    painter.paint(Color::Leaf, "›"),
                    painter.bold(Some(Color::Leaf), &name),
                    painter.paint(Color::Dim, &choice.hint)
                )
            } else {
                format!("  {name}  {}", painter.paint(Color::Dim, &choice.hint))
            }
        })
        .collect()
}

fn status_line(interface: &Interface) -> Option<String> {
    let painter = interface.painter;
    let waiting = |text: &str| {
        format!(
            "{} {}",
            painter.paint(Color::Amber, render::WAITING_MARK),
            painter.paint(Color::Amber, text)
        )
    };
    if interface.confirm.is_some() {
        return Some(format!(
            "{}   {}",
            waiting("undo this?"),
            painter.paint(Color::Dim, "y yes · any other key no")
        ));
    }
    if let Some(approval) = &interface.approval {
        let call = render::tool_line(painter, &approval.tool, &approval.summary);
        let question = if approval.asking_reason {
            waiting("why not? Enter sends it to the model · Esc stops the turn")
        } else {
            format!(
                "{}   {}",
                waiting("run this?"),
                painter.paint(Color::Dim, "y yes · a always · n no, say why · esc stop")
            )
        };
        return Some(format!("{call}\n{question}"));
    }
    super::status::working_lines(interface)
}

/// The input text, scrolled so the cursor stays visible, and the cursor column.
fn input_line(interface: &Interface) -> (String, usize) {
    if let Some((query, found)) = interface.editor.search_view() {
        let label = format!("search: {query}");
        let column = PROMPT.chars().count() + width_of(&label.chars().collect::<Vec<_>>());
        let shown = format!(
            "{label}  {}",
            interface
                .painter
                .paint(Color::Dim, &found.replace('\n', " ↵ "))
        );
        return (shown, column);
    }
    let characters: Vec<char> = interface
        .editor
        .text()
        .chars()
        .map(|character| if character == '\n' { '↵' } else { character })
        .collect();
    let cursor = interface.editor.cursor();
    let room = terminal_width().saturating_sub(PROMPT.chars().count() + 2);
    let mut start = 0;
    while width_of(&characters[start..cursor]) > room {
        start += 1;
    }
    let shown: String = characters[start..].iter().collect();
    let column = PROMPT.chars().count() + width_of(&characters[start..cursor]);
    (shown, column)
}

fn width_of(characters: &[char]) -> usize {
    characters
        .iter()
        .map(|character| character.width().unwrap_or(0))
        .sum()
}

fn footer(interface: &Interface) -> String {
    if let Some(super::keys::Pending::Quit { key, at }) = interface.pending
        && at.elapsed() < super::keys::QUIT_WINDOW
    {
        let hint = format!("  press {key} again to quit");
        return interface.painter.paint(Color::Amber, &hint);
    }
    let tokens = interface.usage.input + interface.usage.cache_read + interface.usage.output;
    let minutes = interface.opened.elapsed().as_secs() / 60;
    let context = match interface.window.filter(|window| *window > 0) {
        Some(window) => format!("{:.0}%", interface.context as f64 * 100.0 / window as f64),
        None => render::thousands(interface.context),
    };
    let text = format!(
        "  {} · ctx {context} · {} tok · {minutes}m · {}",
        interface.model,
        render::thousands(tokens),
        interface.mode
    );
    interface.painter.paint(Color::Dim, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(prefix: &str, count: usize) -> Vec<String> {
        (0..count).map(|index| format!("{prefix}{index}")).collect()
    }

    #[test]
    fn keeps_the_selected_choice_and_the_newest_lines_within_the_room() {
        let mut above = numbered("status", 3);
        let mut choices = numbered("choice", 8);
        fit_to_height(&mut above, &mut choices, 6, 4);
        assert_eq!(above.len(), 0);
        assert_eq!(choices, ["choice3", "choice4", "choice5", "choice6"]);
        let mut above = numbered("status", 5);
        let mut choices = numbered("choice", 2);
        fit_to_height(&mut above, &mut choices, 0, 4);
        assert_eq!(above, ["status3", "status4"]);
        assert_eq!(choices.len(), 2);
    }
}
