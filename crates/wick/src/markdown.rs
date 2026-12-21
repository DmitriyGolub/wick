//! The model's markdown, line by line, as terminal text: headings, emphasis, inline code,
//! lists, quotes, rules, tables and code blocks with a small highlighter; the markers
//! themselves are not shown. Links, bare addresses and paths that exist become OSC 8
//! hyperlinks when stdout is a terminal.

use std::io::IsTerminal;
use std::sync::OnceLock;

use unicode_width::UnicodeWidthChar;

use crate::highlight::{self, Highlighter};
use crate::style::{Color, Painter};
use table::{draw_table, is_separator, table_row};

mod links;

pub use links::targets;
mod table;

const CODE_GUTTER: &str = "▏ ";
const BULLET: &str = "• ";
const QUOTE_BAR: &str = "▎ ";
const RULE_WIDTH: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Plain,
    Bold,
    Italic,
    Struck,
    Code,
    /// A first-level heading, underlined.
    Title,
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
    code: Option<Highlighter>,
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
        if let Some(tag) = line.trim_start().strip_prefix("```") {
            self.in_code = !self.in_code;
            self.code = highlight::language(tag)
                .filter(|_| self.in_code)
                .map(Highlighter::new);
            return Vec::new();
        }
        if self.in_code {
            let gutter = painter.paint(Color::Stem, CODE_GUTTER);
            let code = highlight::paint(painter, self.code.as_mut(), line, Color::Moss);
            return vec![format!("{gutter}{code}")];
        }
        let indent = line.len() - line.trim_start().len();
        let body = line.trim_start();
        if is_rule(body) {
            let rule = "─".repeat(width.clamp(10, RULE_WIDTH));
            return vec![painter.paint(Color::Stem, &rule)];
        }
        let quoted = body.starts_with('>');
        let (lead, body, look) = if let Some((level, title)) = heading(body) {
            let look = match level {
                1 => Look::Title,
                2 => Look::Heading,
                _ => Look::Bold,
            };
            (String::new(), title, look)
        } else if let Some(quoted) = body.strip_prefix('>') {
            let bar = painter.paint(Color::Stem, QUOTE_BAR);
            (
                format!("{}{bar}", " ".repeat(indent)),
                quoted.trim_start(),
                Look::Italic,
            )
        } else if let Some(item) = body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
            let (mark, item) = task_mark(painter, item);
            (format!("{}{mark}", " ".repeat(indent)), item, Look::Plain)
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
        let hang = if quoted {
            lead.clone()
        } else {
            " ".repeat(text_width(&lead))
        };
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
        self.code = None;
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

/// A heading's level and its text.
fn heading(line: &str) -> Option<(usize, &str)> {
    let hashes = line
        .chars()
        .take_while(|character| *character == '#')
        .count();
    (1..=6)
        .contains(&hashes)
        .then(|| line[hashes..].strip_prefix(' '))
        .flatten()
        .map(|title| (hashes, title))
}

/// `---`, `***` or `___`, spaces allowed between: a line across.
fn is_rule(line: &str) -> bool {
    let marks: String = line.chars().filter(|character| *character != ' ').collect();
    marks.len() >= 3
        && ["-", "*", "_"].iter().any(|mark| {
            marks
                .chars()
                .all(|character| character.to_string() == *mark)
        })
}

/// The bullet of a list item, a box for a task item, and the item's text after it.
fn task_mark(painter: Painter, item: &str) -> (String, &str) {
    if let Some(rest) = item.strip_prefix("[ ] ") {
        return (painter.paint(Color::Dim, "☐ "), rest);
    }
    if let Some(rest) = item
        .strip_prefix("[x] ")
        .or_else(|| item.strip_prefix("[X] "))
    {
        return (painter.paint(Color::Leaf, "☑ "), rest);
    }
    (BULLET.to_owned(), item)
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
    let runs = spans_with(text, base, hyperlinks());
    match std::env::current_dir() {
        Ok(folder) if hyperlinks() => links::find_in(runs, &folder),
        _ => runs,
    }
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
        let next = next_marker(rest);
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
        let look = if matches!(base, Look::Heading | Look::Title) {
            base
        } else {
            look
        };
        runs.push((rest[inner_start..inner_start + length].to_owned(), look));
        rest = &rest[inner_start + length + marker.len()..];
    }
    runs
}

/// The first emphasis marker in `text` that has a closing one: where it starts, the marker,
/// the look it gives and the length of the text inside. At the same place the longer marker
/// wins, so `**` is bold rather than two stars.
fn next_marker(text: &str) -> Option<(usize, &'static str, Look, usize)> {
    [
        ("`", Look::Code),
        ("**", Look::Bold),
        ("~~", Look::Struck),
        ("*", Look::Italic),
    ]
    .into_iter()
    .filter_map(|(marker, look)| {
        let start = text.find(marker)?;
        let inside = &text[start + marker.len()..];
        let length = inside.find(marker)?;
        let tight = !inside.starts_with(' ') && !inside[..length].ends_with(' ');
        (length > 0 && (look == Look::Code || tight)).then_some((start, marker, look, length))
    })
    .min_by_key(|(start, marker, ..)| (*start, std::cmp::Reverse(marker.len())))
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
        let painted = match look {
            Look::Plain => text.clone(),
            Look::Bold => painter.bold(None, text),
            Look::Italic => painter.slanted(text),
            Look::Struck => painter.struck(Color::Dim, text),
            Look::Title => painter.underlined(Color::Leaf, text),
            Look::Heading => painter.bold(Some(Color::Leaf), text),
            Look::Code => painter.paint(Color::Added, text),
            Look::Link => painter.paint(Color::Leaf, text),
            Look::Target => {
                output.push_str("\x1b]8;;");
                output.push_str(text);
                output.push_str("\x1b\\");
                open = true;
                continue;
            }
        };
        output.push_str(&painted);
        if std::mem::take(&mut open) {
            output.push_str(LINK_END);
        }
    }
    if open {
        output.push_str(LINK_END);
    }
    output
}

/// Columns `text` takes, colour codes left out: a painted quote bar or task mark is one or two
/// columns, not the length of its codes.
fn text_width(text: &str) -> usize {
    let mut width = 0;
    let mut in_escape = false;
    for character in text.chars() {
        if character == '\x1b' {
            in_escape = true;
        } else if in_escape {
            in_escape = !character.is_ascii_alphabetic();
        } else {
            width += character.width().unwrap_or(0);
        }
    }
    width
}

#[cfg(test)]
mod tests;
