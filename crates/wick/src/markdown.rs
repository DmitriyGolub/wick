//! The model's markdown, line by line, as terminal text: headings, bold, inline code, lists,
//! tables and code blocks. No syntax colors, and the markers themselves are not shown. Links
//! become OSC 8 hyperlinks when stdout is a terminal.

use std::io::IsTerminal;
use std::sync::OnceLock;

use unicode_width::UnicodeWidthChar;

use crate::style::{Color, Painter};
use table::{draw_table, is_separator, table_row};

mod table;

const CODE_GUTTER: &str = "▏ ";
const BULLET: &str = "• ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Plain,
    Bold,
    Code,
    Heading,
    /// The text of a link.
    Link,
    /// Where the link that follows goes; takes no room on screen.
    Target,
}

/// Remembers whether the next line is inside a fenced code block, and the rows of a table
/// that is still arriving.
#[derive(Debug, Default)]
pub struct Markdown {
    in_code: bool,
    table: Vec<Vec<String>>,
}

impl Markdown {
    /// One source line as screen lines no wider than `width`. A fence line gives none; table
    /// rows give none until the table ends, then the whole table.
    pub fn line(&mut self, painter: Painter, line: &str, width: usize) -> Vec<String> {
        if !self.in_code
            && let Some(cells) = table_row(line)
        {
            if !is_separator(&cells) {
                self.table.push(cells);
            }
            return Vec::new();
        }
        let mut lines = self.finish(painter, width);
        lines.extend(self.text_line(painter, line, width));
        lines
    }

    /// A table still held back, drawn now; nothing when there is none.
    pub fn finish(&mut self, painter: Painter, width: usize) -> Vec<String> {
        let rows = std::mem::take(&mut self.table);
        if rows.is_empty() {
            return Vec::new();
        }
        draw_table(painter, &rows, width)
    }

    fn text_line(&mut self, painter: Painter, line: &str, width: usize) -> Vec<String> {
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
        self.table.clear();
    }
}

fn plain_spans(text: &str) -> String {
    spans(text, Look::Plain)
        .into_iter()
        .filter(|(_, look)| *look != Look::Target)
        .map(|(text, _)| text)
        .collect()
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

fn hyperlinks() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::io::stdout().is_terminal())
}

fn spans(text: &str, base: Look) -> Vec<(String, Look)> {
    spans_with(text, base, hyperlinks())
}

/// `[label](url)` in `text`: where it starts, the label, the address and where it ends.
fn find_link(text: &str) -> Option<(usize, &str, &str, usize)> {
    let mut from = 0;
    while let Some(offset) = text[from..].find('[') {
        let start = from + offset;
        let found = text[start..].find("](").and_then(|close| {
            let label = &text[start + 1..start + close];
            let url_start = start + close + 2;
            let url_length = text[url_start..].find(')')?;
            let url = &text[url_start..url_start + url_length];
            let usable = !label.is_empty()
                && !label.contains('[')
                && url.contains("://")
                && !url.contains(char::is_whitespace);
            usable.then_some((start, label, url, url_start + url_length + 1))
        });
        if found.is_some() {
            return found;
        }
        from = start + 1;
    }
    None
}

/// Splits on `**` and backticks into styled runs, and on links when `links` is set; unmatched
/// markers stay as text.
fn spans_with(text: &str, base: Look, links: bool) -> Vec<(String, Look)> {
    let mut runs: Vec<(String, Look)> = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let link = find_link(rest).filter(|_| links);
        let next = [("`", Look::Code), ("**", Look::Bold)]
            .into_iter()
            .filter_map(|(marker, look)| {
                let start = rest.find(marker)?;
                let end = rest[start + marker.len()..].find(marker)?;
                Some((start, marker, look, end))
            })
            .min_by_key(|(start, ..)| *start);
        if let Some((start, label, url, end)) = link
            && next.is_none_or(|(marker_start, ..)| start < marker_start)
        {
            if start > 0 {
                runs.push((rest[..start].to_owned(), base));
            }
            runs.push((url.to_owned(), Look::Target));
            runs.push((label.to_owned(), Look::Link));
            rest = &rest[end..];
            continue;
        }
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
        if *look == Look::Target {
            if let Some(line) = lines.last_mut() {
                line.push((text.clone(), Look::Target));
            }
            continue;
        }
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

/// OSC 8: the text between an opening with an address and an empty closing is a link.
const LINK_END: &str = "\x1b]8;;\x1b\\";

fn paint_spans(painter: Painter, runs: &[(String, Look)]) -> String {
    let mut output = String::new();
    let mut open = false;
    for (text, look) in runs {
        match look {
            Look::Plain => output.push_str(text),
            Look::Bold => output.push_str(&painter.bold(None, text)),
            Look::Heading => output.push_str(&painter.bold(Some(Color::Leaf), text)),
            Look::Code => output.push_str(&painter.paint(Color::Added, text)),
            Look::Target => {
                output.push_str("\x1b]8;;");
                output.push_str(text);
                output.push_str("\x1b\\");
                open = true;
            }
            Look::Link => {
                output.push_str(&painter.paint(Color::Leaf, text));
                if std::mem::take(&mut open) {
                    output.push_str(LINK_END);
                }
            }
        }
    }
    if open {
        output.push_str(LINK_END);
    }
    output
}

fn text_width(text: &str) -> usize {
    text.chars()
        .map(|character| character.width().unwrap_or(0))
        .sum()
}

#[cfg(test)]
mod tests;
