//! The model's todo list: one row above the input while a turn runs, the whole list while
//! Ctrl+T shows it. Both keep a fixed indent and fit the terminal's width, so nothing below moves.

use unicode_width::UnicodeWidthChar;
use wick_tools::{PlanItem, PlanStatus, plan_current};

use super::Interface;
use crate::style::{Color, Painter};

const HEADING: &str = "Todos";
const BRANCH: &str = "⎿ ";
const LEAD: &str = "  ";
/// The rows one step may take in the full list; the rest is cut with an ellipsis.
const MOST_ROWS_PER_ITEM: usize = 3;

fn items(interface: &Interface) -> Vec<PlanItem> {
    interface
        .services
        .plan
        .lock()
        .map_or_else(|_| Vec::new(), |plan| plan.clone())
}

/// A new conversation starts without a plan.
pub fn forget(interface: &Interface) {
    if let Ok(mut plan) = interface.services.plan.lock() {
        plan.clear();
    }
}

fn mark(status: PlanStatus) -> &'static str {
    match status {
        PlanStatus::Done => "☒",
        PlanStatus::Doing => "◼",
        PlanStatus::Pending => "☐",
    }
}

/// The text of a step in its style: done struck through and dim, the running one bold.
fn styled(painter: Painter, status: PlanStatus, text: &str) -> String {
    match status {
        PlanStatus::Done => painter.struck(Color::Dim, text),
        PlanStatus::Doing => painter.bold(Some(Color::Amber), text),
        PlanStatus::Pending => text.to_owned(),
    }
}

fn mark_styled(painter: Painter, status: PlanStatus) -> String {
    match status {
        PlanStatus::Done => painter.paint(Color::Dim, mark(status)),
        PlanStatus::Doing => painter.bold(Some(Color::Amber), mark(status)),
        PlanStatus::Pending => mark(status).to_owned(),
    }
}

fn done_count(items: &[PlanItem]) -> usize {
    items
        .iter()
        .filter(|item| item.status == PlanStatus::Done)
        .count()
}

/// `  Todos 1/3 ⎿ ◼ run the tests`, one row cut to the width, while a turn runs and a step is
/// left.
fn row(interface: &Interface) -> Option<String> {
    interface.turn.started?;
    row_for(
        interface.painter,
        &items(interface),
        super::screen::terminal_width().saturating_sub(1),
    )
}

fn row_for(painter: Painter, items: &[PlanItem], width: usize) -> Option<String> {
    let current = plan_current(items)?;
    let count = format!("{HEADING} {}/{}", done_count(items), items.len());
    let plain_head = format!("{LEAD}{count} {BRANCH}{} ", mark(current.status));
    let room = width.saturating_sub(crate::text::visible_width(&plain_head));
    let text = crate::text::cut(&one_line(&current.text), room);
    let head = format!(
        "{LEAD}{} {}{} ",
        painter.paint(Color::Dim, &count),
        painter.paint(Color::Dim, BRANCH),
        mark_styled(painter, current.status)
    );
    Some(head + &styled(painter, current.status, &text))
}

/// Ctrl+T: the whole list above the input in place of its one row, until the next Ctrl+T.
pub fn toggle(interface: &mut Interface) {
    if items(interface).is_empty() {
        interface.hints.todos_shown = false;
        interface.say("no todos yet; the model makes the list for tasks of several steps");
        return;
    }
    interface.hints.todos_shown = !interface.hints.todos_shown;
}

/// What goes above the input: every step after Ctrl+T, else the one row during a turn.
pub fn live_lines(interface: &Interface) -> Vec<String> {
    let items = items(interface);
    if interface.hints.todos_shown && !items.is_empty() {
        let width = super::screen::terminal_width().saturating_sub(1);
        return list_lines(interface.painter, &items, width);
    }
    row(interface).into_iter().collect()
}

fn list_lines(painter: Painter, items: &[PlanItem], width: usize) -> Vec<String> {
    let heading = format!("{HEADING} · {}/{} done", done_count(items), items.len());
    let mut lines = vec![format!("{LEAD}{}", painter.bold(None, &heading))];
    let indent = LEAD.chars().count() + BRANCH.chars().count() + 2;
    let room = width.saturating_sub(indent).max(1);
    for (index, item) in items.iter().enumerate() {
        let branch = if index == 0 {
            painter.paint(Color::Dim, BRANCH)
        } else {
            " ".repeat(BRANCH.chars().count())
        };
        let rows = wrap(&one_line(&item.text), room, MOST_ROWS_PER_ITEM);
        for (row_index, row) in rows.iter().enumerate() {
            let lead = if row_index == 0 {
                format!("{LEAD}{branch}{} ", mark_styled(painter, item.status))
            } else {
                " ".repeat(indent)
            };
            lines.push(lead + &styled(painter, item.status, row));
        }
    }
    lines
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `text` in rows of at most `room` columns, broken at spaces where it can be, at most
/// `most_rows` rows, the last cut with an ellipsis when more was left.
fn wrap(text: &str, room: usize, most_rows: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::new();
    for word in text.split(' ') {
        let needed = crate::text::visible_width(&row)
            + usize::from(!row.is_empty())
            + crate::text::visible_width(word);
        if needed <= room {
            if !row.is_empty() {
                row.push(' ');
            }
            row.push_str(word);
            continue;
        }
        if !row.is_empty() {
            rows.push(std::mem::take(&mut row));
        }
        for character in word.chars() {
            if crate::text::visible_width(&row) + character.width().unwrap_or(0) > room {
                rows.push(std::mem::take(&mut row));
            }
            row.push(character);
        }
    }
    rows.push(row);
    if rows.len() > most_rows {
        let rest = rows[most_rows - 1..].join(" ");
        rows.truncate(most_rows - 1);
        rows.push(crate::text::cut(&rest, room));
    }
    rows
}

#[cfg(test)]
mod tests;
