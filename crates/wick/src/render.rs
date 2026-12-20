//! Lines both the print mode and the interface show: tool calls, diffs, notices, the turn summary.

use std::time::Duration;

use unicode_width::UnicodeWidthChar;

use wick_wire::Usage;

use crate::style::{Color, Painter};

pub const ANSWER_MARK: &str = "⢿";
pub const DONE_MARK: &str = "⠿";
pub const WAITING_MARK: &str = "⣿";
pub const FAILED_MARK: &str = "⡇";
pub const THOUGHT_MARK: &str = "∴";
const STEM: &str = "│ ";
const DIFF_LINES_SHOWN: usize = 12;
const DIFF_WIDTH: usize = 72;

pub fn stem(painter: Painter, text: &str) -> String {
    format!("{}{text}", painter.paint(Color::Stem, STEM))
}

pub fn tool_line(painter: Painter, name: &str, summary: &str) -> String {
    let name = painter.paint(Color::Moss, &format!("{name:<5}"));
    stem(painter, &format!("{name} {summary}"))
}

pub fn failed_line(painter: Painter) -> String {
    stem(
        painter,
        &painter.paint(Color::Rose, &format!("{FAILED_MARK} failed")),
    )
}

pub fn notice_line(painter: Painter, text: &str) -> String {
    format!(
        "{} {}",
        painter.paint(Color::Amber, WAITING_MARK),
        painter.paint(Color::Amber, text)
    )
}

/// The changed lines of an `edit` result, on a red or green background.
pub fn diff_lines(painter: Painter, output: &str) -> Vec<String> {
    let changed: Vec<&str> = output
        .lines()
        .skip(1)
        .filter(|line| line.contains(" -") || line.contains(" +"))
        .collect();
    let mut lines: Vec<String> = changed
        .iter()
        .take(DIFF_LINES_SHOWN)
        .map(|line| {
            let added = line
                .trim_start()
                .split_once(' ')
                .is_some_and(|(_, rest)| rest.starts_with('+'));
            let color = if added { Color::Added } else { Color::Removed };
            let padded = format!("{line:<DIFF_WIDTH$}");
            stem(painter, &painter.on(color, &painter.paint(color, &padded)))
        })
        .collect();
    if changed.len() > DIFF_LINES_SHOWN {
        lines.push(stem(
            painter,
            &painter.paint(
                Color::Dim,
                &format!("… {} more lines", changed.len() - DIFF_LINES_SHOWN),
            ),
        ));
    }
    lines
}

pub fn thought_line(painter: Painter, seconds: u64) -> String {
    painter.italic(Color::Dim, &format!("{THOUGHT_MARK} thought {seconds}s"))
}

pub fn finish_line(painter: Painter, usage: Usage, elapsed_ms: u64) -> String {
    let seconds = Duration::from_millis(elapsed_ms).as_secs();
    let text = format!(
        "{} in · {} out · cache {:.0}% · {seconds}s",
        thousands(usage.input + usage.cache_read),
        thousands(usage.output),
        usage.cache_hit_rate() * 100.0
    );
    format!(
        "{} {}",
        painter.paint(Color::Moss, DONE_MARK),
        painter.paint(Color::Dim, &text)
    )
}

pub fn thousands(count: u64) -> String {
    if count < 1000 {
        return count.to_string();
    }
    format!("{:.1}k", count as f64 / 1000.0)
}

/// Splits a line at spaces to fit `width` columns. Continuations keep the line's indent, and a
/// word longer than the line is cut where it must be.
pub fn wrap(line: &str, width: usize) -> Vec<String> {
    let width = width.max(10);
    let indent: String = line
        .chars()
        .take_while(|character| *character == ' ')
        .collect();
    let mut pieces = Vec::new();
    let mut current = String::new();
    let mut used = 0;
    for word in line.split_inclusive(' ') {
        let word_width = text_width(word.trim_end());
        if used > indent.len() && used + word_width > width {
            pieces.push(current.trim_end().to_owned());
            current.clone_from(&indent);
            used = indent.len();
        }
        for character in word.chars() {
            let character_width = character.width().unwrap_or(0);
            if used + character_width > width && character != ' ' {
                pieces.push(std::mem::take(&mut current));
                used = 0;
            }
            current.push(character);
            used += character_width;
        }
    }
    pieces.push(current.trim_end().to_owned());
    pieces
}

fn text_width(text: &str) -> usize {
    text.chars()
        .map(|character| character.width().unwrap_or(0))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_at_spaces_and_keeps_the_indent() {
        assert_eq!(
            wrap("  one two three four", 12),
            ["  one two", "  three four"]
        );
        assert_eq!(wrap("short", 40), ["short"]);
        assert_eq!(wrap("abcdefghijklmn", 10), ["abcdefghij", "klmn"]);
    }

    #[test]
    fn counts_read_short() {
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(9_697), "9.7k");
    }
}
