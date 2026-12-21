use std::path::Path;

use unicode_width::UnicodeWidthStr;
use wick_wire::Client;

use crate::config;
use crate::paths::Paths;
use crate::style::{Color, Painter};
use crate::text::{cut, cut_front};

/// The mascot as pixels, two per terminal row: `o` and `a` flame, `l` leaf, `s` stem.
const MASCOT: [&str; 10] = [
    ".....o.....",
    "....oao....",
    "...oaaao...",
    "....oao....",
    ".....s.....",
    ".ll..s..ll.",
    "llll.s.llll",
    "..lllslll..",
    ".....s.....",
    ".....s.....",
];

/// Narrower than this, the mascot is left out so the facts keep their room.
const MASCOT_FROM_WIDTH: usize = 50;
/// The column of the hints' second part.
const HINT_COLUMN: usize = 24;

/// The start screen for `wick` without a prompt: mascot, where it is, which model it would use.
/// Every line fits the terminal; on a narrow one the mascot goes and the hints break in two.
pub fn show(interactive: bool, model: Option<&str>) {
    for line in lines(interactive, model) {
        println!("{line}");
    }
}

/// The start screen as lines, for printing or for the interface to draw after `/clear`.
pub fn lines(interactive: bool, model: Option<&str>) -> Vec<String> {
    let mut lines = Vec::new();
    let painter = Painter::for_stdout();
    let width = crossterm::terminal::size().map_or(80, |(columns, _)| usize::from(columns));
    let root = std::env::current_dir().unwrap_or_default();
    let with_mascot = width >= MASCOT_FROM_WIDTH;
    let room = width.saturating_sub(if with_mascot { 20 } else { 3 });
    let facts = [
        format!(
            "{}  {}",
            painter.paint(Color::Leaf, "wick"),
            painter.paint(Color::Dim, env!("CARGO_PKG_VERSION"))
        ),
        painter.paint(Color::Dim, &cut("a small coding agent for any model", room)),
        String::new(),
        format!(
            "{}  {}",
            painter.paint(Color::Dim, "project"),
            cut_front(&project_line(&root), room.saturating_sub(9))
        ),
        format!(
            "{}  {}",
            painter.paint(Color::Dim, "model  "),
            cut(
                &model.map_or_else(model_line, str::to_owned),
                room.saturating_sub(9),
            )
        ),
    ];
    lines.push(String::new());
    for (index, fact) in facts.iter().enumerate() {
        if with_mascot {
            let art = mascot_row(painter, MASCOT[index * 2], MASCOT[index * 2 + 1]);
            lines.push(format!("  {art}   {fact}"));
        } else if !fact.is_empty() {
            lines.push(format!("  {fact}"));
        }
    }
    lines.push(String::new());
    if let Some(news) = crate::update::cached_notice() {
        lines.push(format!(
            "  {}",
            painter.paint(Color::Amber, &cut(&news, room))
        ));
        lines.push(String::new());
    }
    for (command, what) in hints(interactive) {
        lines.extend(hint(painter, width, command, what));
    }
    lines.push(String::new());
    lines
}

fn hints(interactive: bool) -> Vec<(&'static str, &'static str)> {
    if interactive {
        vec![
            (
                "type a task, Enter",
                "wick reads, edits and runs commands, asking first",
            ),
            (
                "/help",
                "keys and commands · esc stops a turn · ctrl+d quits",
            ),
        ]
    } else {
        vec![
            ("wick -p \"task\"", "run one task and print the answer"),
            (
                "wick -m provider/model",
                "pick a model, e.g. ollama/qwen3-coder",
            ),
            ("wick --help", "all options"),
        ]
    }
}

/// `command` and what it does on one line, or on two when the line would not fit.
fn hint(painter: Painter, width: usize, command: &str, what: &str) -> Vec<String> {
    let what_width = UnicodeWidthStr::width(what);
    if 2 + HINT_COLUMN + 2 + what_width < width {
        return vec![format!(
            "  {}  {}",
            painter.paint(Color::Moss, &format!("{command:<HINT_COLUMN$}")),
            painter.paint(Color::Dim, what)
        )];
    }
    let mut lines = vec![format!(
        "  {}",
        painter.paint(Color::Moss, &cut(command, width.saturating_sub(3)))
    )];
    for part in crate::markdown::wrap_plain(what, width.saturating_sub(5)) {
        lines.push(format!(
            "    {}",
            painter.paint(Color::Dim, part.trim_end())
        ));
    }
    lines
}

fn pixel_color(pixel: u8) -> Option<Color> {
    match pixel {
        b'o' => Some(Color::Flame),
        b'a' => Some(Color::Amber),
        b'l' => Some(Color::Leaf),
        b's' => Some(Color::Moss),
        _ => None,
    }
}

fn mascot_row(painter: Painter, top: &str, bottom: &str) -> String {
    top.bytes()
        .zip(bottom.bytes())
        .map(
            |(upper, lower)| match (pixel_color(upper), pixel_color(lower)) {
                (Some(upper), Some(lower)) if upper == lower => painter.paint(upper, "█"),
                (Some(upper), Some(lower)) => painter.pair(upper, lower, "▀"),
                (Some(upper), None) => painter.paint(upper, "▀"),
                (None, Some(lower)) => painter.paint(lower, "▄"),
                (None, None) => " ".to_owned(),
            },
        )
        .collect()
}

fn project_line(root: &Path) -> String {
    let shown = crate::paths::shown(root);
    match git_branch(root) {
        Some(branch) => format!("{shown} · {branch}"),
        None => shown,
    }
}

pub fn git_branch(root: &Path) -> Option<String> {
    let head = root
        .ancestors()
        .find_map(|folder| std::fs::read_to_string(folder.join(".git/HEAD")).ok())?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_owned)
}

/// The model a session would start with: the config, the last `/model` choice or a local
/// server.
fn model_line() -> String {
    let paths = Paths::detect();
    let configured = config::load(&paths.config_file())
        .ok()
        .and_then(|config| config.model_name().map(str::to_owned));
    if let Some(model) = configured {
        return format!("{model} · from config");
    }
    if let Some(model) = crate::providers::remembered(&paths) {
        return format!("{model} · chosen with /model");
    }
    match Client::new().find_local_server() {
        Some(server) => {
            let model = server.models.first().cloned().unwrap_or_default();
            let port = crate::providers::port(&server.base_url);
            format!("{model} · local server on :{port}")
        }
        None => "none yet · start a local server or pass -m".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_wraps_on_a_narrow_terminal_and_keeps_every_word() {
        let what = "keys and commands · esc stops a turn · ctrl+d quits";
        for width in [30, 40, 60] {
            let lines = hint(Painter::plain(), width, "/help", what);
            assert!(lines.iter().all(|line| line.width() < width), "{lines:?}");
            let words: Vec<&str> = lines
                .iter()
                .flat_map(|line| line.split_whitespace())
                .collect();
            assert!(words.ends_with(&["ctrl+d", "quits"]), "{lines:?}");
        }
        assert_eq!(hint(Painter::plain(), 100, "/help", what).len(), 1);
    }
}
