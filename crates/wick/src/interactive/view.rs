//! The live area under the conversation: what runs, the list above the input, the input and
//! the footer.

use unicode_width::UnicodeWidthChar;

use super::Interface;
use super::screen::{Live, terminal_height, terminal_width};
use crate::render;
use crate::style::Color;

const PROMPT: &str = "❯ ";
const VIM_NORMAL_PROMPT: &str = "❮ ";
const RULE: &str = "─";
/// The most of the width the names in a list above the input take, in percent, so their
/// descriptions keep some room.
const NAME_SHARE_PERCENT: usize = 60;
/// Columns of a running command kept before the details after it give way.
const SUMMARY_KEPT: usize = 16;

pub fn live(interface: &Interface) -> Live {
    let painter = interface.painter;
    let mut lines = activity_lines(interface);
    if let Some(approval) = interface
        .approval
        .as_ref()
        .filter(|open| !open.asking_reason)
    {
        return dialog_live(interface, approval, lines);
    }
    let width = terminal_width();
    let rule = painter.paint(Color::Stem, &RULE.repeat(width.saturating_sub(1)));
    let most_rows = terminal_height().saturating_sub(4).max(1);
    let (input, input_row, column) = input_rows(interface, most_rows);
    let mut bottom = vec![rule.clone()];
    for (index, row) in input.iter().enumerate() {
        let lead = if index == 0 && interface.editor.vim_normal() {
            painter.paint(Color::Amber, VIM_NORMAL_PROMPT)
        } else if index == 0 {
            painter.paint(super::mode::color(&interface.modes.current), PROMPT)
        } else {
            " ".repeat(PROMPT.chars().count())
        };
        let known = |name: &str| interface.runs_command(name);
        bottom.push(lead + &super::marks::paint_row(painter, row, index == 0, known));
    }
    bottom.push(rule);
    bottom.extend(footer(interface));
    let panel_room = terminal_height().saturating_sub(bottom.len() + 3);
    bottom.extend(super::agents_panel::lines(interface, panel_room));
    let mut choices = choice_lines(interface);
    let room = terminal_height().saturating_sub(1 + bottom.len());
    let viewed_room = room.saturating_sub(choices.len().min(MOST_CHOICES));
    if let Some(viewed) = super::agents_panel::viewed_lines(interface, viewed_room) {
        lines = viewed;
    }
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

/// A question waiting for an answer takes the place of the input; the footer keeps the mode.
fn dialog_live(interface: &Interface, approval: &super::Approval, mut lines: Vec<String>) -> Live {
    let (mut bottom, selected_row) = super::approval::dialog(interface, approval);
    let mode = &interface.modes.current;
    let color = super::mode::color(mode);
    bottom.push(interface.painter.paint(color, &format!("  {mode}")));
    let room = terminal_height().saturating_sub(1 + bottom.len());
    fit_to_height(&mut lines, &mut Vec::new(), 0, room);
    let cursor_row = lines.len() + selected_row;
    lines.extend(bottom);
    Live {
        lines,
        cursor_row,
        cursor_column: 2,
    }
}

/// What is happening above the input, always in this order: the answer line arriving (blank
/// while none does, so the live area keeps its height), the status with what runs now under
/// it, or a question; the plan, queued prompts and news of an update.
fn activity_lines(interface: &Interface) -> Vec<String> {
    let painter = interface.painter;
    let mut lines = Vec::new();
    if interface.turn.started.is_some() || !interface.stream.partial.is_empty() {
        lines.push(answer_line(interface));
    }
    if let Some(status) = status_line(interface) {
        lines.extend(status.split('\n').map(str::to_owned));
    }
    lines.extend(super::plan_view::live_lines(interface));
    lines.extend(super::workflows::live_lines(interface));
    lines.extend(queued_lines(interface));
    lines.extend(interface.plan_offer_lines());
    if let Some((_, waiting)) = &interface.stream.echo.deferred {
        lines.push(format!("  {}", painter.paint(Color::Dim, waiting)));
    }
    if interface.hints.undone_prompt.is_some() {
        let hint = "the undone prompt is back in the input · / starts a command in its place";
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

/// The unfinished line of the answer, under the answer it belongs to; blank while none.
fn answer_line(interface: &Interface) -> String {
    if interface.stream.partial.is_empty() {
        return String::new();
    }
    let prefix = if interface.stream.in_answer {
        "  ".to_owned()
    } else {
        format!(
            "{} ",
            interface.painter.paint(Color::Leaf, render::ANSWER_MARK)
        )
    };
    prefix + &interface.stream.partial
}

/// What runs now, for the line under the status: the call, the thought, or the calls that
/// looked around so far.
fn now_line(interface: &Interface) -> Option<String> {
    let painter = interface.painter;
    if let Some(line) = running_tool_line(interface) {
        return Some(line);
    }
    if let Some(thinking) = &interface.stream.thinking {
        let last = thinking
            .tail
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let room = terminal_width().saturating_sub(6);
        let start = last.chars().count().saturating_sub(room);
        let shown: String = last.chars().skip(start).collect();
        return Some(format!(
            "{} {}",
            painter.paint(Color::Dim, render::THOUGHT_MARK),
            painter.italic(Color::Dim, &shown)
        ));
    }
    let exploring = &interface.stream.exploring;
    (!exploring.steps.is_empty()).then(|| super::explore::live_line(painter, exploring, None))
}

/// Messages typed while the turn runs, on the band a prompt has, with how to take one back.
fn queued_lines(interface: &Interface) -> Vec<String> {
    let painter = interface.painter;
    let width = terminal_width().saturating_sub(1);
    let mut lines: Vec<String> = interface
        .queued
        .iter()
        .map(|queued| {
            let text = crate::text::fit(&format!("› {}", queued.replace('\n', " ↵ ")), width);
            let padding = width.saturating_sub(crate::text::visible_width(&text));
            painter.on(Color::Shade, &format!("{text}{}", " ".repeat(padding)))
        })
        .collect();
    if !lines.is_empty() {
        let note = format!("{}Queued · ↑ edits", super::working::BRANCH);
        lines.push(format!("  {}", painter.paint(Color::Dim, &note)));
    }
    lines
}

/// Rows the list under the input takes at most; a longer list scrolls with the selection.
const MOST_CHOICES: usize = 12;
/// A command that runs this long gets the hint that Ctrl+B sends it to the background.
const BACKGROUND_HINT_AFTER: std::time::Duration = std::time::Duration::from_secs(2);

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
        .unwrap_or(0)
        .min(terminal_width() * NAME_SHARE_PERCENT / 100);
    choices
        .iter()
        .enumerate()
        .map(|(index, choice)| {
            let name = format!("{:<widest$}", crate::text::cut(&choice.name, widest));
            if index == selected {
                format!(
                    "{} {}  {}",
                    painter.paint(Color::Leaf, "❯"),
                    painter.bold(Some(Color::Leaf), &name),
                    painter.paint(Color::Dim, &choice.hint)
                )
            } else {
                format!("  {name}  {}", painter.paint(Color::Dim, &choice.hint))
            }
        })
        .collect()
}

/// A running call that only looks around, as part of the gathered block, with its time.
fn exploring_line(interface: &Interface, name: &str, summary: &str) -> Option<String> {
    if interface.hints.subagent {
        return None;
    }
    let steps = super::explore::steps(name, summary)?;
    let running = interface
        .turn
        .tool_started
        .map_or_else(Default::default, |started| started.elapsed());
    let now = steps.first().map(|step| (step, running));
    let exploring = &interface.stream.exploring;
    Some(super::explore::live_line(interface.painter, exploring, now))
}

/// The running call on one line, with what a long one is doing now or its newest output; a
/// call that only looks around shows as part of the gathered block.
fn running_tool_line(interface: &Interface) -> Option<String> {
    let (name, summary) = interface.turn.running_tool.as_ref()?;
    let painter = interface.painter;
    if let Some(line) = exploring_line(interface, name, summary) {
        return Some(line);
    }
    let lead = if interface.hints.subagent {
        painter.paint(Color::Dim, "agent ↳ ")
    } else {
        String::new()
    };
    let progress = interface
        .services
        .progress
        .lock()
        .map_or_else(|_| String::new(), |progress| progress.clone());
    let now = progress
        .lines()
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned();
    let elapsed = interface
        .turn
        .tool_started
        .map(|started| super::working::duration(started.elapsed()));
    let backgrounds = name == "bash"
        && interface
            .agents
            .tool_running_for()
            .is_some_and(|running| running >= BACKGROUND_HINT_AFTER);
    let mut details: Vec<String> = elapsed
        .into_iter()
        .chain(Some(now).filter(|now| !now.is_empty()))
        .chain(backgrounds.then(|| "ctrl+b to run in background".to_owned()))
        .collect();
    let wanted = summary.chars().count().min(SUMMARY_KEPT);
    let (detail, room) = loop {
        let detail = if details.is_empty() {
            String::new()
        } else {
            format!(" ({})", details.join(" · "))
        };
        let used =
            crate::text::visible_width(&lead) + name.chars().count() + detail.chars().count();
        let room = terminal_width().saturating_sub(used + 8);
        if room >= wanted || details.len() <= 1 {
            break (detail, room);
        }
        details.pop();
    };
    Some(format!(
        "{lead}{}  {}{}",
        painter.paint(Color::Moss, name),
        crate::text::cut(summary, room),
        painter.paint(Color::Dim, &detail)
    ))
}

fn status_line(interface: &Interface) -> Option<String> {
    if let Some(lines) = super::undo::question_lines(interface) {
        return Some(lines.join("\n"));
    }
    if let Some(approval) = interface
        .approval
        .as_ref()
        .filter(|open| open.asking_reason)
    {
        return Some(super::approval::dialog(interface, approval).0.join("\n"));
    }
    if interface.approval.is_some() {
        return None;
    }
    if let Some(ask) = &interface.hints.asking {
        let question = ask.question();
        return Some(render::question_line(
            interface.painter,
            &question,
            "y yes · any other key no",
        ));
    }
    super::working::working_lines(interface, now_line(interface))
}

/// The input as rows, the row the cursor is on and its column after the prompt.
fn input_rows(interface: &Interface, most_rows: usize) -> (Vec<String>, usize, usize) {
    if let Some(masked) = super::onboarding::masked(interface) {
        return masked;
    }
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
    if interface.editor.text().is_empty() && !interface.queued.is_empty() {
        let placeholder = "↑ edits the queued messages";
        return (vec![interface.painter.paint(Color::Dim, placeholder)], 0, 0);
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
            .map(|line| crate::text::fit(&format!("  {line}"), width))
            .collect();
    }
    let width = terminal_width().saturating_sub(1);
    vec![super::footer::line(interface, width)]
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
