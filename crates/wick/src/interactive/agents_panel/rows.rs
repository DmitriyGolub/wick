//! The panel's rows: main, each agent with what it does, its time and tokens, each background
//! command, and a line of keys.

use std::fmt::Write as _;
use std::time::Instant;

use super::{Entry, Key, State, duration};
use crate::interactive::Interface;
use crate::interactive::screen::terminal_width;
use crate::render;
use crate::style::{Color, Painter};

const SPINNER: [&str; 4] = ["◐", "◓", "◑", "◒"];
const SPINNER_STEP_MS: u128 = 200;
/// Agent rows shown at most; more scroll with the selection.
const MOST_ROWS: usize = 6;
/// Narrower than this, a row shows only the time beside what the agent does.
const FULL_STATS_WIDTH: usize = 70;
const SELECTED: &str = "❯ ";
const UNSELECTED: &str = "  ";
const FOCUSED_KEYS: &str =
    "enter to view · x to stop · ctrl+x ctrl+k to stop all agents · esc back";
const IDLE_KEYS: &str = "↓ on an empty input selects an agent";

/// One row: whose it is, its mark, name, what it does and its numbers.
pub(super) struct Row {
    pub key: Option<Key>,
    pub mark: &'static str,
    pub color: Color,
    pub name: String,
    pub doing: String,
    pub stats: String,
}

/// Every row, main first; only main when nothing else ran.
pub(super) fn rows(interface: &Interface) -> Vec<Row> {
    let wide = terminal_width() >= FULL_STATS_WIDTH;
    let mut rows = vec![main_row(interface)];
    rows.extend(
        interface
            .agents
            .entries
            .iter()
            .map(|entry| entry_row(entry, wide, interface.spending.is_local())),
    );
    rows.extend(interface.services.jobs.list().into_iter().map(job_row));
    rows
}

fn main_row(interface: &Interface) -> Row {
    let running = interface
        .agents
        .entries
        .iter()
        .any(|entry| entry.is_running() && matches!(entry.key, Key::Subagent(_)));
    let doing = if running {
        "Waiting for its subagent".to_owned()
    } else {
        interface
            .turn
            .running_tool
            .as_ref()
            .map(|(name, summary)| super::intake::doing(name, summary))
            .or_else(|| interface.turn.started.map(|_| "Working".to_owned()))
            .unwrap_or_default()
    };
    let (usage, totals) = interface.spending.main();
    let mut stats = String::new();
    if terminal_width() >= FULL_STATS_WIDTH && totals.lines > 0 {
        stats = tokens(&usage);
        if let Some(cost) = cost_label(totals) {
            let _ = write!(stats, " · {cost}");
        }
    }
    Row {
        key: None,
        mark: "◼",
        color: Color::Leaf,
        name: "main".into(),
        doing,
        stats,
    }
}

fn entry_row(entry: &Entry, wide: bool, local: bool) -> Row {
    let (mark, color) = match entry.state {
        State::Running => (spinner(entry.started), Color::Flame),
        State::Waiting => ("!", Color::Amber),
        State::Done => ("✓", Color::Leaf),
        State::Failed => ("✗", Color::Rose),
        State::Stopped => ("◼", Color::Amber),
    };
    let doing = match entry.state {
        State::Done => "done".to_owned(),
        State::Failed => "failed".to_owned(),
        State::Stopped => "stopped".to_owned(),
        _ if entry.doing.is_empty() => "Starting".to_owned(),
        _ => entry.doing.clone(),
    };
    let mut stats = duration(entry.elapsed());
    if wide {
        let _ = write!(stats, " · {}", tokens(&entry.usage));
        let cost = if local {
            Some("free".to_owned())
        } else {
            entry.spend.label()
        };
        if let Some(cost) = cost {
            let _ = write!(stats, " · {cost}");
        }
    }
    Row {
        key: Some(entry.key.clone()),
        mark,
        color,
        name: entry.name.clone(),
        doing,
        stats,
    }
}

/// `↓ 57.1k ↑ 1.2k tokens`: what went in, the cache included, and what came out.
fn tokens(usage: &wick_wire::Usage) -> String {
    let input = render::thousands(usage.input + usage.cache_read);
    let output = render::thousands(usage.output);
    format!("↓ {input} ↑ {output} tokens")
}

/// `$0.012`, `free` on a local model, nothing while a reply had no price.
fn cost_label(totals: crate::spend::Totals) -> Option<String> {
    if totals.local == totals.lines {
        Some("free".into())
    } else if totals.unknown == 0 {
        Some(crate::spend::dollars_label(totals.dollars))
    } else {
        None
    }
}

fn job_row(job: wick_tools::JobView) -> Row {
    let (mark, color) = match job.state.as_str() {
        "running" => ("$", Color::Flame),
        "exited with 0" => ("✓", Color::Leaf),
        _ => ("✗", Color::Rose),
    };
    let last = if job.last_line.is_empty() {
        String::new()
    } else {
        format!(" · {}", job.last_line)
    };
    Row {
        key: Some(Key::Job(job.id.clone())),
        mark,
        color,
        name: job.id,
        doing: crate::text::one_line(&format!("{}{last}", job.command), 200),
        stats: format!("{} · {}", age(job.seconds), job.state),
    }
}

fn spinner(started: Instant) -> &'static str {
    let frame = started.elapsed().as_millis() / SPINNER_STEP_MS;
    SPINNER[usize::try_from(frame).unwrap_or(0) % SPINNER.len()]
}

fn age(seconds: u64) -> String {
    duration(std::time::Duration::from_secs(seconds))
}

/// The panel under the footer, at most `most_rows` lines; nothing while only main is there.
pub fn lines(interface: &Interface, most_rows: usize) -> Vec<String> {
    let rows = rows(interface);
    if rows.len() < 2 || most_rows < 3 {
        return Vec::new();
    }
    let width = terminal_width().saturating_sub(1);
    let agents = &interface.agents;
    let (start, shown) = window(rows.len(), most_rows, agents.focus.unwrap_or(0));
    let name_width = rows
        .iter()
        .map(|row| row.name.chars().count())
        .max()
        .unwrap_or(0)
        .min((width / 4).max(8));
    let mut lines: Vec<String> = rows
        .iter()
        .enumerate()
        .skip(start)
        .take(shown)
        .map(|(index, row)| {
            let picked = agents.focus == Some(index);
            let viewed = agents.focus.is_none() && row.key.is_some() && row.key == agents.viewing;
            row_line(interface.painter, row, picked || viewed, name_width, width)
        })
        .collect();
    let keys = if agents.focus.is_some() {
        FOCUSED_KEYS
    } else {
        IDLE_KEYS
    };
    lines.push(format!("  {}", interface.painter.paint(Color::Dim, keys)));
    lines
}

/// The first row shown and how many, so the selected row is among them and the rows and the
/// line of keys fit in `most_rows`.
pub(super) fn window(count: usize, most_rows: usize, selected: usize) -> (usize, usize) {
    let shown = count.min(most_rows.saturating_sub(1)).min(MOST_ROWS + 1);
    let selected = selected.min(count.saturating_sub(1));
    ((selected + 1).saturating_sub(shown), shown)
}

pub(super) fn row_line(
    painter: Painter,
    row: &Row,
    selected: bool,
    name_width: usize,
    width: usize,
) -> String {
    let lead = if selected {
        painter.paint(Color::Leaf, SELECTED)
    } else {
        UNSELECTED.to_owned()
    };
    let name = crate::text::cut(&row.name, name_width);
    let name = format!("{name:<name_width$}");
    let name = if selected {
        painter.bold(Some(Color::Leaf), &name)
    } else {
        name
    };
    let stats_room = width.saturating_sub(2 + 2 + name_width + 4);
    let stats = crate::text::cut(&row.stats, stats_room);
    let used = 2 + 2 + name_width + 2 + stats.chars().count() + 2;
    let room = width.saturating_sub(used);
    let doing = if room < 6 {
        String::new()
    } else {
        let cut = crate::text::cut(&row.doing, room);
        format!("{cut:<room$}")
    };
    format!(
        "{lead}{} {name}  {}  {}",
        painter.paint(row.color, row.mark),
        painter.paint(Color::Dim, &doing),
        painter.paint(Color::Dim, &stats)
    )
}
