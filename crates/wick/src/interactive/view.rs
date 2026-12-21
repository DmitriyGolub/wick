//! The live area under the conversation: what runs, the list above the input, the input and
//! the footer.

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
    let most_rows = terminal_height().saturating_sub(4).max(1);
    let (input, input_row, column) = input_rows(interface, most_rows);
    let mut bottom = vec![rule.clone()];
    for (index, row) in input.iter().enumerate() {
        let lead = if index == 0 {
            painter.paint(Color::Moss, PROMPT)
        } else {
            " ".repeat(PROMPT.chars().count())
        };
        bottom.push(lead + row);
    }
    bottom.push(rule);
    bottom.extend(footer(interface));
    let mut choices = choice_lines(interface);
    let room = terminal_height().saturating_sub(1 + bottom.len());
    fit_to_height(&mut lines, &mut choices, interface.completion.index, room);
    lines.extend(choices);
    let cursor_row = lines.len() + 1 + input_row;
    let cursor_column = PROMPT.chars().count() + column;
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
    if let Some(thinking) = &interface.stream.thinking {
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
    if !interface.stream.partial.is_empty() {
        let prefix = if interface.stream.in_answer {
            "  ".to_owned()
        } else {
            format!("{} ", painter.paint(Color::Leaf, render::ANSWER_MARK))
        };
        lines.push(prefix + &interface.stream.partial);
    }
    lines.extend(running_tool_lines(interface));
    for (index, queued) in interface.queued.iter().enumerate() {
        let mut text = format!("queued: {}", queued.replace('\n', " ↵ "));
        if index + 1 == interface.queued.len() {
            text.push_str(" · ↑ edits");
        }
        lines.push(format!("  {}", painter.paint(Color::Dim, &text)));
    }
    if let Some(status) = status_line(interface) {
        lines.extend(status.split('\n').map(str::to_owned));
    }
    if let Some(offer) = interface.plan_offer_line() {
        lines.push(format!("  {}", painter.paint(Color::Leaf, &offer)));
    }
    if interface.hints.undone_prompt {
        let hint = "the undone prompt is back in the input · Ctrl+U clears it";
        lines.push(format!("  {}", painter.paint(Color::Dim, hint)));
    }
    let width = terminal_width();
    if let Some(news) = &interface.services.update {
        let pad = width.saturating_sub(news.chars().count() + 2);
        lines.push(format!(
            "{}{}",
            " ".repeat(pad),
            painter.paint(Color::Amber, news)
        ));
    }
    lines
}

/// Rows the list under the input takes at most; a longer list scrolls with the selection.
const MOST_CHOICES: usize = 12;

/// Keeps the lines above the input within `room` rows, so the live area never scrolls into the
/// scrollback: the selected choice and its neighbours first, then the newest lines above them.
fn fit_to_height(above: &mut Vec<String>, choices: &mut Vec<String>, selected: usize, room: usize) {
    let selected = selected.min(choices.len().saturating_sub(1));
    let shown = room.min(choices.len()).min(MOST_CHOICES);
    let start = (selected + 1).saturating_sub(shown).min(choices.len());
    choices.drain(..start);
    choices.truncate(shown);
    let excess = above.len().saturating_sub(room - choices.len());
    above.drain(..excess);
}

/// The `/` list above the input, the picked line marked.
fn choice_lines(interface: &Interface) -> Vec<String> {
    let painter = interface.painter;
    if interface.completion.keys_shown {
        let lines = super::keys::panel_lines(terminal_width().saturating_sub(1));
        return lines
            .iter()
            .map(|line| painter.paint(Color::Dim, line))
            .collect();
    }
    let choices = interface.choices();
    let selected = interface
        .completion
        .index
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

/// The running tool, with what a long one is doing now and the newest lines of its output.
fn running_tool_lines(interface: &Interface) -> Vec<String> {
    let Some((name, summary)) = interface.turn.running_tool.as_ref() else {
        return Vec::new();
    };
    let painter = interface.painter;
    let mut line = render::tool_line(painter, name, summary);
    if interface.hints.subagent {
        line = super::transcript::nest(painter, vec![line]).concat();
    }
    let progress = interface
        .services
        .progress
        .lock()
        .map_or_else(|_| String::new(), |progress| progress.clone());
    let (now, tail) = progress.split_once('\n').unwrap_or((&progress, ""));
    let mut lines = vec![if now.is_empty() {
        line
    } else {
        format!("{line} {}", painter.paint(Color::Dim, &format!("· {now}")))
    }];
    let room = terminal_width().saturating_sub(4);
    for output in tail.lines() {
        let cut: String = output.chars().take(room).collect();
        lines.push(format!(
            "  {}",
            painter.paint(Color::Dim, &format!("│ {cut}"))
        ));
    }
    lines
}

fn status_line(interface: &Interface) -> Option<String> {
    if let Some(lines) = super::undo::question_lines(interface) {
        return Some(lines.join("\n"));
    }
    if let Some(approval) = &interface.approval {
        return Some(approval_lines(interface, approval).join("\n"));
    }
    super::working::working_lines(interface)
}

/// The call waiting for an answer, what it would change, and the question.
fn approval_lines(interface: &Interface, approval: &super::Approval) -> Vec<String> {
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
    let keys = if approval.preview.unsandboxed {
        "y yes · n no, say why · esc stop"
    } else {
        "y yes · a always · n no, say why · esc stop"
    };
    lines.push(if approval.asking_reason {
        let question = "why not? Enter sends it to the model · Esc stops the turn";
        render::notice_line(painter, question)
    } else {
        render::question_line(painter, approval.preview.question, keys)
    });
    lines
}

/// The input as rows, the row the cursor is on and its column after the prompt.
fn input_rows(interface: &Interface, most_rows: usize) -> (Vec<String>, usize, usize) {
    if let Some((query, found)) = interface.editor.search_view() {
        let label = format!("search: {query}");
        let column = width_of(&label.chars().collect::<Vec<_>>());
        let shown = format!(
            "{label}  {}",
            interface
                .painter
                .paint(Color::Dim, &found.replace('\n', " ↵ "))
        );
        return (vec![shown], 0, column);
    }
    let characters: Vec<char> = interface.editor.text().chars().collect();
    let room = terminal_width().saturating_sub(PROMPT.chars().count() + 1);
    wrap_input(&characters, interface.editor.cursor(), room, most_rows)
}

/// Each line of the text wrapped at `room` columns, kept to `most_rows` rows that hold the
/// cursor, with the cursor's row and column among them.
fn wrap_input(
    characters: &[char],
    cursor: usize,
    room: usize,
    most_rows: usize,
) -> (Vec<String>, usize, usize) {
    let mut rows = vec![String::new()];
    let mut column = 0;
    let mut at = None;
    for (index, character) in characters.iter().enumerate() {
        let width = character.width().unwrap_or(0);
        if *character != '\n' && column + width > room {
            rows.push(String::new());
            column = 0;
        }
        if index == cursor {
            at = Some((rows.len() - 1, column));
        }
        if *character == '\n' {
            rows.push(String::new());
            column = 0;
        } else if let Some(row) = rows.last_mut() {
            row.push(*character);
            column += width;
        }
    }
    let (row, column) = at.unwrap_or_else(|| {
        if column >= room {
            rows.push(String::new());
            column = 0;
        }
        (rows.len() - 1, column)
    });
    let first = (row + 1).saturating_sub(most_rows.max(1));
    let shown = rows
        .into_iter()
        .skip(first)
        .take(most_rows.max(1))
        .collect();
    (shown, row - first, column)
}

fn width_of(characters: &[char]) -> usize {
    characters
        .iter()
        .map(|character| character.width().unwrap_or(0))
        .sum()
}

fn footer(interface: &Interface) -> Vec<String> {
    if let Some(super::keys::Pending::Quit { key, at }) = interface.pending
        && at.elapsed() < super::keys::QUIT_WINDOW
    {
        let hint = format!("  press {key} again to quit");
        return vec![interface.painter.paint(Color::Amber, &hint)];
    }
    if let Some(super::keys::Pending::Clear { at }) = interface.pending
        && at.elapsed() < super::keys::CLEAR_WINDOW
    {
        let hint = "  press Esc again to clear the input; ↑ brings it back";
        return vec![interface.painter.paint(Color::Amber, hint)];
    }
    if let Some(super::keys::Pending::Escape(at)) = interface.pending
        && at.elapsed() < super::keys::CLEAR_WINDOW
    {
        let hint = "  press Esc again to rewind to an earlier prompt";
        return vec![interface.painter.paint(Color::Amber, hint)];
    }
    if let Some(lines) = &interface.services.statusline.lines {
        let width = terminal_width().saturating_sub(1);
        return lines
            .iter()
            .map(|line| super::screen::fit(&format!("  {line}"), width))
            .collect();
    }
    vec![default_footer(interface)]
}

/// wick's own footer: model, context, tokens, cache, cost, time and mode.
fn default_footer(interface: &Interface) -> String {
    let tokens = interface.meter.usage.input
        + interface.meter.usage.cache_read
        + interface.meter.usage.output;
    let minutes = interface.meter.opened.elapsed().as_secs() / 60;
    let context = interface.meter.context_label(interface.model.window);
    let cache = if interface.meter.usage.input + interface.meter.usage.cache_read > 0 {
        format!(
            " · cache {:.0}%",
            interface.meter.usage.cache_hit_rate() * 100.0
        )
    } else {
        String::new()
    };
    let cost = interface
        .meter
        .spend
        .label()
        .map_or_else(String::new, |label| format!(" · {label}"));
    let mut text = format!(
        "  {} · ctx {context} · {} tok{cache}{cost} · {minutes}m · {}",
        interface.model.name,
        render::thousands(tokens),
        interface.modes.current
    );
    if let Some(remote) = super::remote::footer_text(interface) {
        text.push_str(" · ");
        text.push_str(&remote);
    }
    let idle = interface.turn.started.is_none() && interface.approval.is_none();
    if idle && interface.editor.is_empty() {
        text.push_str(" · ? keys");
    }
    interface.painter.paint(Color::Dim, &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbered(prefix: &str, count: usize) -> Vec<String> {
        (0..count).map(|index| format!("{prefix}{index}")).collect()
    }

    #[test]
    fn wraps_long_lines_and_breaks_at_newlines() {
        let text: Vec<char> = "abcdefgh\nij".chars().collect();
        let (rows, row, column) = wrap_input(&text, text.len(), 5, 10);
        assert_eq!(rows, ["abcde", "fgh", "ij"]);
        assert_eq!((row, column), (2, 2));
        let (rows, row, column) = wrap_input(&text, 5, 5, 10);
        assert_eq!((rows.len(), row, column), (3, 1, 0));
        let (rows, row, column) = wrap_input(&text, 0, 5, 2);
        assert_eq!(rows, ["abcde", "fgh"]);
        assert_eq!((row, column), (0, 0));
        let full: Vec<char> = "abcde".chars().collect();
        assert_eq!(
            wrap_input(&full, 5, 5, 10),
            (vec!["abcde".into(), String::new()], 1, 0)
        );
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
