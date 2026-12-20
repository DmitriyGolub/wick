use std::path::Path;

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use wick_wire::Client;

use crate::config;
use crate::paths::Paths;
use crate::style::{Color, Painter};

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
pub fn show(interactive: bool, chosen: Option<&str>) {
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
            cut(&model_line(chosen), room.saturating_sub(9))
        ),
    ];
    println!();
    for (index, fact) in facts.iter().enumerate() {
        if with_mascot {
            let art = mascot_row(painter, MASCOT[index * 2], MASCOT[index * 2 + 1]);
            println!("  {art}   {fact}");
        } else if !fact.is_empty() {
            println!("  {fact}");
        }
    }
    println!();
    if let Some(news) = crate::update::cached_notice() {
        println!("  {}", painter.paint(Color::Amber, &cut(&news, room)));
        println!();
    }
    for (command, what) in hints(interactive) {
        hint(painter, width, command, what);
    }
    println!();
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
fn hint(painter: Painter, width: usize, command: &str, what: &str) {
    let what_width = UnicodeWidthStr::width(what);
    if 2 + HINT_COLUMN + 2 + what_width < width {
        println!(
            "  {}  {}",
            painter.paint(Color::Moss, &format!("{command:<HINT_COLUMN$}")),
            painter.paint(Color::Dim, what)
        );
        return;
    }
    println!(
        "  {}",
        painter.paint(Color::Moss, &cut(command, width.saturating_sub(3)))
    );
    println!(
        "    {}",
        painter.paint(Color::Dim, &cut(what, width.saturating_sub(5)))
    );
}

/// The end of `text` in `room` columns, for paths, whose last folders say the most.
fn cut_front(text: &str, room: usize) -> String {
    let reversed: String = text.chars().rev().collect();
    cut(&reversed, room).chars().rev().collect()
}

/// `text` cut to `room` columns, an ellipsis marking the cut.
fn cut(text: &str, room: usize) -> String {
    if UnicodeWidthStr::width(text) <= room {
        return text.to_owned();
    }
    let mut used = 0;
    let mut kept = String::new();
    for character in text.chars() {
        used += UnicodeWidthChar::width(character).unwrap_or(0);
        if used + 1 > room {
            break;
        }
        kept.push(character);
    }
    kept + "…"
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
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let shown = match home
        .as_deref()
        .and_then(|home| root.strip_prefix(home).ok())
    {
        Some(relative) => format!("~/{}", relative.display()),
        None => root.display().to_string(),
    };
    match git_branch(root) {
        Some(branch) => format!("{shown} · {branch}"),
        None => shown,
    }
}

fn git_branch(root: &Path) -> Option<String> {
    let head = root
        .ancestors()
        .find_map(|folder| std::fs::read_to_string(folder.join(".git/HEAD")).ok())?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_owned)
}

/// The model the session starts with: `-m`, the config, the last `/model` choice or a local
/// server.
fn model_line(chosen: Option<&str>) -> String {
    if let Some(model) = chosen {
        return format!("{model} · from -m");
    }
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
            let port = server
                .base_url
                .rsplit(':')
                .next()
                .unwrap_or_default()
                .trim_end_matches("/v1");
            format!("{model} · local server on :{port}")
        }
        None => "none yet · start a local server or pass -m".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_to_the_room_with_an_ellipsis() {
        assert_eq!(cut("short", 10), "short");
        assert_eq!(cut("~/projects/wick", 8), "~/proje…");
        assert_eq!(cut_front("~/projects/wick", 8), "…ts/wick");
        assert_eq!(UnicodeWidthStr::width(cut("修复测试修复", 7).as_str()), 7);
    }
}
