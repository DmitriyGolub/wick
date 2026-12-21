//! Where the model's `old` text sits in the file, also when it differs from the file in ways
//! that do not change the meaning: trailing spaces, indentation, quote and dash styles.

/// One piece of the file to replace: a byte range and the text that goes there.
#[derive(Debug, PartialEq, Eq)]
pub struct Replacement {
    pub start: usize,
    pub end: usize,
    pub new: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Located {
    Found(Vec<Replacement>, &'static str),
    /// More than one place matches; the lines where each starts.
    Ambiguous(Vec<usize>),
    Nothing,
}

/// How two lines may differ and still count as the same, from strictest to loosest.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Level {
    TrailingSpaces,
    Indentation,
    Punctuation,
}

impl Level {
    fn same(self, file_line: &str, wanted: &str) -> bool {
        match self {
            Self::TrailingSpaces => file_line.trim_end() == wanted.trim_end(),
            Self::Indentation => file_line.trim() == wanted.trim(),
            Self::Punctuation => {
                plain_punctuation(file_line.trim()) == plain_punctuation(wanted.trim())
            }
        }
    }

    fn note(self) -> &'static str {
        match self {
            Self::TrailingSpaces => " (matched ignoring trailing spaces)",
            Self::Indentation => " (matched ignoring indentation; new was indented like the file)",
            Self::Punctuation => " (matched ignoring quote and dash styles)",
        }
    }
}

pub fn locate(text: &str, old: &str, new: &str, all: bool) -> Located {
    let hits: Vec<usize> = text.match_indices(old).map(|(at, _)| at).collect();
    if hits.len() == 1 || (all && !hits.is_empty()) {
        let replacements = hits
            .into_iter()
            .map(|start| Replacement {
                start,
                end: start + old.len(),
                new: new.to_owned(),
            })
            .collect();
        return Located::Found(replacements, "");
    }
    if hits.len() > 1 {
        return Located::Ambiguous(hits.iter().map(|at| line_of(text, *at)).collect());
    }
    let lines = line_starts(text);
    let wanted: Vec<&str> = old.lines().collect();
    if wanted.is_empty() {
        return Located::Nothing;
    }
    for level in [
        Level::TrailingSpaces,
        Level::Indentation,
        Level::Punctuation,
    ] {
        let windows = windows(&lines, &wanted, level);
        match windows.len() {
            0 => {}
            1 => return found(text, &lines, &windows, old, new, level),
            _ if all => return found(text, &lines, &windows, old, new, level),
            _ => {
                return Located::Ambiguous(windows.iter().map(|first| first + 1).collect());
            }
        }
    }
    Located::Nothing
}

fn windows(lines: &[(usize, &str)], wanted: &[&str], level: Level) -> Vec<usize> {
    let mut found: Vec<usize> = Vec::new();
    for first in 0..(lines.len() + 1).saturating_sub(wanted.len()) {
        let overlaps = found.last().is_some_and(|last| first < last + wanted.len());
        let matches = wanted
            .iter()
            .enumerate()
            .all(|(offset, want)| level.same(lines[first + offset].1, want));
        if matches && !overlaps {
            found.push(first);
        }
    }
    found
}

fn found(
    text: &str,
    lines: &[(usize, &str)],
    windows: &[usize],
    old: &str,
    new: &str,
    level: Level,
) -> Located {
    let wanted: Vec<&str> = old.lines().collect();
    let replacements = windows
        .iter()
        .map(|&first| {
            let start = lines[first].0;
            let last = &lines[first + wanted.len() - 1];
            let mut end = last.0 + last.1.len();
            if old.ends_with('\n') && text[end..].starts_with('\n') {
                end += 1;
            }
            let file_lines: Vec<&str> = lines[first..first + wanted.len()]
                .iter()
                .map(|(_, line)| *line)
                .collect();
            let new = if level == Level::TrailingSpaces {
                new.to_owned()
            } else {
                reindent(new, &wanted, &file_lines)
            };
            Replacement { start, end, new }
        })
        .collect();
    Located::Found(replacements, level.note())
}

/// Gives each line of `new` the indentation the file uses where `old` used another one.
fn reindent(new: &str, wanted: &[&str], file_lines: &[&str]) -> String {
    let mut pairs: Vec<(&str, &str)> = wanted
        .iter()
        .zip(file_lines)
        .filter(|(want, _)| !want.trim().is_empty())
        .map(|(want, line)| (leading(want), leading(line)))
        .collect();
    pairs.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
    let unit = indent_unit(wanted);
    let tabs = file_lines.iter().any(|line| leading(line).contains('\t'));
    let mut output: String = new
        .lines()
        .map(|line| {
            if line.trim().is_empty() {
                return line.to_owned();
            }
            let indent = leading(line);
            match pairs.iter().find(|(from, _)| indent.starts_with(from)) {
                Some((from, to)) => {
                    let rest = &indent[from.len()..];
                    let rest = if tabs {
                        rest.replace(&" ".repeat(unit), "\t")
                    } else {
                        rest.to_owned()
                    };
                    format!("{to}{rest}{}", &line[indent.len()..])
                }
                None => line.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    if new.ends_with('\n') {
        output.push('\n');
    }
    output
}

/// The smallest step between the space indentations of `lines`, 4 when there is none.
fn indent_unit(lines: &[&str]) -> usize {
    let mut widths: Vec<usize> = lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| leading(line).len())
        .collect();
    widths.sort_unstable();
    widths.dedup();
    widths
        .windows(2)
        .map(|pair| pair[1] - pair[0])
        .chain(widths.first().copied().filter(|width| *width > 0))
        .min()
        .unwrap_or(4)
}

fn leading(line: &str) -> &str {
    &line[..line.len() - line.trim_start().len()]
}

/// Curly quotes, long dashes and no-break spaces written as their plain forms.
pub fn plain_punctuation(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' => '\'',
            '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{201f}' => '"',
            '\u{2010}'..='\u{2015}' | '\u{2212}' => '-',
            '\u{00a0}' | '\u{2002}'..='\u{200a}' | '\u{202f}' => ' ',
            other => other,
        })
        .collect()
}

pub fn line_starts(text: &str) -> Vec<(usize, &str)> {
    let mut at = 0;
    text.split('\n')
        .map(|line| {
            let start = at;
            at += line.len() + 1;
            (start, line)
        })
        .collect()
}

pub fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

/// `old` and `new` without the line numbers a model copied from `read` output, if every
/// line of `old` carries one.
pub fn without_line_numbers(old: &str, new: &str) -> Option<(String, String)> {
    let numbered = |line: &str| number_end(line).is_some();
    if !old.lines().all(numbered) {
        return None;
    }
    let strip = |text: &str| {
        let mut stripped: Vec<&str> = text
            .lines()
            .map(|line| number_end(line).map_or(line, |end| &line[end..]))
            .collect();
        if text.ends_with('\n') {
            stripped.push("");
        }
        stripped.join("\n")
    };
    Some((strip(old), strip(new)))
}

/// Where the text starts after a `   12│` or `   12→` line number prefix.
fn number_end(line: &str) -> Option<usize> {
    let digits = line.trim_start();
    let rest = digits.trim_start_matches(|character: char| character.is_ascii_digit());
    if rest.len() == digits.len() {
        return None;
    }
    let separator = rest
        .chars()
        .next()
        .filter(|mark| ['│', '→'].contains(mark))?;
    Some(line.len() - rest.len() + separator.len_utf8())
}

/// `old` and `new` with `\n`, `\t`, `\"` and `\'` turned into what they stand for, when the
/// model escaped its text twice.
pub fn unescaped(old: &str, new: &str) -> Option<(String, String)> {
    let plain = unescape(old);
    (plain != old).then(|| (plain, unescape(new)))
}

fn unescape(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut characters = text.chars().peekable();
    while let Some(character) = characters.next() {
        let replaced = match (character, characters.peek()) {
            ('\\', Some('n')) => Some('\n'),
            ('\\', Some('t')) => Some('\t'),
            ('\\', Some(quote @ ('"' | '\'' | '`' | '\\'))) => Some(*quote),
            _ => None,
        };
        match replaced {
            Some(replacement) => {
                output.push(replacement);
                characters.next();
            }
            None => output.push(character),
        }
    }
    output
}

#[cfg(test)]
mod tests;
