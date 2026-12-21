//! wick's own footer: the items `[statusline] items` names, in that order, with the context as
//! the share that is left; items drop from the right when the terminal is narrow.

use super::Interface;
use crate::render;
use crate::style::{Color, Painter};

/// Every item the footer can show, with what it shows.
pub const ITEMS: [(&str, &str); 10] = [
    ("model", "the model's name"),
    ("context", "how much of the context is left"),
    (
        "tokens",
        "the prompt size of the last request; /usage has the totals",
    ),
    ("cache", "share of the input read from the cache"),
    ("cost", "what the session cost so far"),
    (
        "today",
        "what today cost in every session, from the spend ledger",
    ),
    ("time", "minutes since the start"),
    ("mode", "the permission mode"),
    ("branch", "the git branch"),
    ("cwd", "the project folder"),
];
pub const DEFAULT_ITEMS: [&str; 6] = ["model", "context", "cache", "cost", "time", "mode"];
const SEPARATOR: &str = " · ";
const LEAD: &str = "  ";
/// Used shares of the window above which the context turns amber, then rose.
const WARN_PERCENT: u64 = 80;
const ALARM_PERCENT: u64 = 90;

/// The footer line, at most `width` columns wide.
pub fn line(interface: &Interface, width: usize) -> String {
    let mut pieces: Vec<(String, Color)> = interface
        .services
        .statusline
        .items
        .iter()
        .filter_map(|item| piece(interface, item))
        .collect();
    if let Some(jobs) = super::jobs_view::footer_item(interface) {
        pieces.push((jobs, Color::Amber));
    }
    if let Some(remote) = super::remote::footer_text(interface) {
        pieces.push((remote, Color::Dim));
    }
    let idle = interface.turn.started.is_none() && interface.approval.is_none();
    if idle && interface.editor.is_empty() {
        pieces.push(("? keys".to_owned(), Color::Dim));
    }
    join_within(interface.painter, &pieces, width)
}

fn piece(interface: &Interface, item: &str) -> Option<(String, Color)> {
    let meter = &interface.meter;
    let text = match item {
        "model" if interface.model.name.is_empty() => "no model".to_owned(),
        "model" => interface.model.name.clone(),
        "context" => {
            return Some(context(
                meter.context,
                interface.model.window,
                !meter.reported,
            ));
        }
        "tokens" => tokens(meter),
        "cache" if meter.usage.input + meter.usage.cache_read > 0 => {
            format!("cache {:.0}%", meter.usage.cache_hit_rate() * 100.0)
        }
        "cost" => meter.spend.label()?,
        "today" => {
            let today = interface.spending.today();
            (today.lines > 0)
                .then(|| format!("today {}", crate::spend::dollars_label(today.dollars)))?
        }
        "time" => format!("{}m", meter.opened.elapsed().as_secs() / 60),
        "mode" => return Some(mode(interface)),
        "branch" => interface.services.statusline.branch.clone()?,
        "cwd" => interface.root.file_name()?.to_string_lossy().into_owned(),
        _ => return None,
    };
    Some((text, Color::Dim))
}

/// The mode in its colour, with `⇧tab` while nothing runs.
fn mode(interface: &Interface) -> (String, Color) {
    let current = &interface.modes.current;
    let idle = interface.turn.started.is_none() && interface.approval.is_none();
    let text = if idle {
        format!("{current} ⇧tab")
    } else {
        current.clone()
    };
    (text, super::mode::color(current))
}

/// `ctx 34% left` once the window is known, amber above 80% used and rose above 90%; the token
/// count otherwise. `~` marks an estimate, when the provider reports no usage.
pub fn context(used: u64, window: Option<u64>, estimated: bool) -> (String, Color) {
    let mark = if estimated && used > 0 { "~" } else { "" };
    match window.filter(|window| *window > 0) {
        Some(window) => {
            let percent = (used * 100 / window).min(100);
            let color = if percent > ALARM_PERCENT {
                Color::Rose
            } else if percent > WARN_PERCENT {
                Color::Amber
            } else {
                Color::Dim
            };
            (format!("ctx {mark}{}% left", 100 - percent), color)
        }
        None => (format!("ctx {mark}{}", render::thousands(used)), Color::Dim),
    }
}

/// `prompt 12.3k`: what the last request sent, so it follows the conversation's size; the
/// session's sums are in `/usage`.
fn tokens(meter: &super::state::Meter) -> String {
    if meter.reported {
        format!("prompt {}", render::thousands(meter.last_prompt))
    } else {
        format!("prompt ~{}", render::thousands(meter.context))
    }
}

/// The pieces that fit in `width`, in order, the first piece that does not fit and every one
/// after it left out.
fn join_within(painter: Painter, pieces: &[(String, Color)], width: usize) -> String {
    let mut line = LEAD.to_owned();
    let mut used = LEAD.len();
    for (index, (text, color)) in pieces.iter().enumerate() {
        let separator = if index == 0 { "" } else { SEPARATOR };
        let added = separator.chars().count() + text.chars().count();
        if used + added > width {
            break;
        }
        used += added;
        line.push_str(&painter.paint(Color::Dim, separator));
        line.push_str(&painter.paint(*color, text));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dim(text: &str) -> (String, Color) {
        (text.to_owned(), Color::Dim)
    }

    #[test]
    fn the_context_shows_what_is_left_and_warns_when_it_fills() {
        assert_eq!(
            context(32_768, Some(131_072), false),
            ("ctx 75% left".into(), Color::Dim)
        );
        assert_eq!(context(85, Some(100), false).1, Color::Amber);
        assert_eq!(
            context(95, Some(100), true),
            ("ctx ~5% left".into(), Color::Rose)
        );
        assert_eq!(context(120, Some(100), false).0, "ctx 0% left");
        assert_eq!(context(12_345, None, true).0, "ctx ~12.3k");
        assert_eq!(context(0, None, true).0, "ctx 0");
    }

    #[test]
    fn items_drop_from_the_right_when_narrow() {
        let pieces = [dim("qwen"), dim("ctx 80% left"), dim("ask")];
        let painter = Painter::plain();
        assert_eq!(
            join_within(painter, &pieces, 80),
            "  qwen · ctx 80% left · ask"
        );
        assert_eq!(join_within(painter, &pieces, 21), "  qwen · ctx 80% left");
        assert_eq!(join_within(painter, &pieces, 5), "  ");
    }

    #[test]
    fn the_default_items_are_known_items() {
        assert!(
            DEFAULT_ITEMS
                .iter()
                .all(|item| ITEMS.iter().any(|(name, _)| name == item))
        );
    }
}
