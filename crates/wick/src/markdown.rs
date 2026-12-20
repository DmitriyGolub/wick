//! The model's markdown, line by line, as terminal text: headings, bold, inline code, lists and
//! code blocks. No syntax colors, and the markers themselves are not shown.

use unicode_width::UnicodeWidthChar;

use crate::style::{Color, Painter};

const CODE_GUTTER: &str = "▏ ";
const BULLET: &str = "• ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Plain,
    Bold,
    Code,
    Heading,
}

/// Remembers whether the next line is inside a fenced code block.
#[derive(Debug, Default)]
pub struct Markdown {
    in_code: bool,
}

impl Markdown {
    /// One source line as screen lines no wider than `width`. A fence line gives none.
    pub fn line(&mut self, painter: Painter, line: &str, width: usize) -> Vec<String> {
        if line.trim_start().starts_with("```") {
            self.in_code = !self.in_code;
            return Vec::new();
        }
        if self.in_code {
            let gutter = painter.paint(Color::Stem, CODE_GUTTER);
            return vec![format!("{gutter}{}", painter.paint(Color::Moss, line))];
        }
        let indent = line.len() - line.trim_start().len();
        let body = line.trim_start();
        let (lead, body, look) = if let Some(title) = heading(body) {
            (String::new(), title, Look::Heading)
        } else if let Some(item) = body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
            (format!("{}{BULLET}", " ".repeat(indent)), item, Look::Plain)
        } else if let Some((number, item)) = numbered(body) {
            (
                format!("{}{number} ", " ".repeat(indent)),
                item,
                Look::Plain,
            )
        } else {
            (" ".repeat(indent), body, Look::Plain)
        };
        let pieces = wrap_spans(&spans(body, look), width.saturating_sub(text_width(&lead)));
        let hang = " ".repeat(text_width(&lead));
        pieces
            .iter()
            .enumerate()
            .map(|(index, piece)| {
                let start = if index == 0 { &lead } else { &hang };
                format!("{start}{}", paint_spans(painter, piece))
            })
            .collect()
    }

    pub fn reset(&mut self) {
        self.in_code = false;
    }
}

/// Plain text cut into lines of at most `width` columns at spaces, for text that is not markdown.
pub fn wrap_plain(text: &str, width: usize) -> Vec<String> {
    wrap_spans(&[(text.to_owned(), Look::Plain)], width)
        .into_iter()
        .map(|runs| runs.into_iter().map(|(text, _)| text).collect())
        .collect()
}

fn heading(line: &str) -> Option<&str> {
    let hashes = line
        .chars()
        .take_while(|character| *character == '#')
        .count();
    (1..=6)
        .contains(&hashes)
        .then(|| line[hashes..].strip_prefix(' '))
        .flatten()
}

fn numbered(line: &str) -> Option<(&str, &str)> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let rest = line[digits..].strip_prefix(". ")?;
    Some((&line[..=digits], rest))
}

/// Splits on `**` and backticks into styled runs; unmatched markers stay as text.
fn spans(text: &str, base: Look) -> Vec<(String, Look)> {
    let mut runs: Vec<(String, Look)> = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let next = [("`", Look::Code), ("**", Look::Bold)]
            .into_iter()
            .filter_map(|(marker, look)| {
                let start = rest.find(marker)?;
                let end = rest[start + marker.len()..].find(marker)?;
                Some((start, marker, look, end))
            })
            .min_by_key(|(start, ..)| *start);
        let Some((start, marker, look, length)) = next else {
            runs.push((rest.to_owned(), base));
            break;
        };
        if start > 0 {
            runs.push((rest[..start].to_owned(), base));
        }
        let inner_start = start + marker.len();
        let look = if base == Look::Heading { base } else { look };
        runs.push((rest[inner_start..inner_start + length].to_owned(), look));
        rest = &rest[inner_start + length + marker.len()..];
    }
    runs
}

/// Wraps styled runs at spaces by visible width; a word longer than the line is cut.
fn wrap_spans(runs: &[(String, Look)], width: usize) -> Vec<Vec<(String, Look)>> {
    let width = width.max(10);
    let mut lines = vec![Vec::new()];
    let mut used = 0;
    for (text, look) in runs {
        for word in text.split_inclusive(' ') {
            let word_width = text_width(word.trim_end());
            if used > 0 && used + word_width > width {
                trim_line_end(lines.last_mut());
                lines.push(Vec::new());
                used = 0;
            }
            for character in word.chars() {
                let character_width = character.width().unwrap_or(0);
                if used + character_width > width && character != ' ' {
                    lines.push(Vec::new());
                    used = 0;
                }
                if used == 0 && character == ' ' {
                    continue;
                }
                push_char(lines.last_mut(), character, *look);
                used += character_width;
            }
        }
    }
    lines
}

fn push_char(line: Option<&mut Vec<(String, Look)>>, character: char, look: Look) {
    let Some(line) = line else {
        return;
    };
    match line.last_mut() {
        Some((text, last)) if *last == look => text.push(character),
        _ => line.push((character.to_string(), look)),
    }
}

fn trim_line_end(line: Option<&mut Vec<(String, Look)>>) {
    if let Some((text, _)) = line.and_then(|line| line.last_mut()) {
        let trimmed = text.trim_end().len();
        text.truncate(trimmed);
    }
}

fn paint_spans(painter: Painter, runs: &[(String, Look)]) -> String {
    runs.iter()
        .map(|(text, look)| match look {
            Look::Plain => text.clone(),
            Look::Bold => painter.bold(None, text),
            Look::Heading => painter.bold(Some(Color::Leaf), text),
            Look::Code => painter.paint(Color::Added, text),
        })
        .collect()
}

fn text_width(text: &str) -> usize {
    text.chars()
        .map(|character| character.width().unwrap_or(0))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(lines: &[&str], width: usize) -> Vec<String> {
        let mut markdown = Markdown::default();
        let painter = Painter::plain();
        lines
            .iter()
            .flat_map(|line| markdown.line(painter, line, width))
            .collect()
    }

    #[test]
    fn hides_markers_and_fences() {
        let shown = plain(
            &[
                "# Fix",
                "Use **bold** and `code`.",
                "```rust",
                "let x = 1;",
                "```",
            ],
            80,
        );
        assert_eq!(shown, ["Fix", "Use bold and code.", "▏ let x = 1;"]);
    }

    #[test]
    fn list_items_hang_under_their_bullet() {
        let shown = plain(&["- one two three four five", "2. six seven"], 16);
        assert_eq!(shown, ["• one two three", "  four five", "2. six seven"]);
    }

    #[test]
    fn unmatched_markers_stay_as_text() {
        assert_eq!(plain(&["2 * 3 and a ` tick"], 80), ["2 * 3 and a ` tick"]);
    }
}
