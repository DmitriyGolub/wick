use std::path::Path;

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

/// The start screen for `wick` without a prompt: mascot, where it is, which model it would use.
pub fn show(interactive: bool) {
    let painter = Painter::for_stdout();
    let root = std::env::current_dir().unwrap_or_default();
    let facts = [
        format!(
            "{}  {}",
            painter.paint(Color::Leaf, "wick"),
            painter.paint(Color::Dim, env!("CARGO_PKG_VERSION"))
        ),
        painter.paint(Color::Dim, "a small coding agent for any model"),
        String::new(),
        format!(
            "{}  {}",
            painter.paint(Color::Dim, "project"),
            project_line(&root)
        ),
        format!("{}  {}", painter.paint(Color::Dim, "model  "), model_line()),
    ];
    println!();
    for (index, fact) in facts.iter().enumerate() {
        let art = mascot_row(painter, MASCOT[index * 2], MASCOT[index * 2 + 1]);
        println!("  {art}   {fact}");
    }
    println!();
    if let Some(news) = crate::update::cached_notice() {
        println!("  {}", painter.paint(Color::Amber, &news));
        println!();
    }
    let hint = |command: &str, what: &str| {
        println!(
            "  {}  {}",
            painter.paint(Color::Moss, &format!("{command:<24}")),
            painter.paint(Color::Dim, what)
        );
    };
    if interactive {
        hint(
            "type a task, Enter",
            "wick reads, edits and runs commands, asking first",
        );
        hint(
            "/help",
            "keys and commands · esc stops a turn · ctrl+d quits",
        );
    } else {
        hint("wick -p \"task\"", "run one task and print the answer");
        hint(
            "wick -m provider/model",
            "pick a model, e.g. ollama/qwen3-coder",
        );
        hint("wick --help", "all options");
    }
    println!();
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

fn model_line() -> String {
    let configured = config::load(&Paths::detect().config_file())
        .ok()
        .and_then(|config| config.model_name().map(str::to_owned));
    if let Some(model) = configured {
        return format!("{model} · from config");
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
