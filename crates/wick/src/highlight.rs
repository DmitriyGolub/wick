//! A small syntax highlighter for code blocks and diffs: comments, strings, numbers, keywords
//! and type names, by keyword lists and a few rules per language instead of grammars.

use std::ops::Range;

use crate::style::{Color, Painter};

mod languages;

pub use languages::Language;

/// What a piece of a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Plain,
    Keyword,
    Text,
    Number,
    Comment,
    Type,
}

impl Token {
    /// The palette color of the token; plain text keeps the color around it.
    pub fn color(self) -> Option<Color> {
        match self {
            Self::Plain => None,
            Self::Keyword => Some(Color::Flame),
            Self::Text => Some(Color::Amber),
            Self::Number => Some(Color::Leaf),
            Self::Comment => Some(Color::Dim),
            Self::Type => Some(Color::Added),
        }
    }
}

/// The language a code fence's tag or a file's extension names.
pub fn language(name: &str) -> Option<&'static Language> {
    let name = name.trim().to_ascii_lowercase();
    let name = name.rsplit('.').next().unwrap_or(&name);
    languages::ALL
        .iter()
        .find(|language| language.names.contains(&name))
}

/// The language of a file by its extension, or by its name for files such as `Makefile`.
pub fn language_of_path(path: &str) -> Option<&'static Language> {
    let file = path.rsplit('/').next().unwrap_or(path);
    if file.contains('.') {
        language(file)
    } else {
        languages::ALL
            .iter()
            .find(|language| language.file_names.contains(&file))
    }
}

/// Cuts lines of one language into tokens, remembering a block comment or a long string that
/// runs on into the next line.
#[derive(Debug, Clone, Copy)]
pub struct Highlighter {
    language: &'static Language,
    open_block: Option<usize>,
}

impl Highlighter {
    pub fn new(language: &'static Language) -> Self {
        Self {
            language,
            open_block: None,
        }
    }

    /// The pieces of one line, in order, together exactly the line.
    pub fn tokens<'line>(&mut self, line: &'line str) -> Vec<(Token, &'line str)> {
        let mut tokens = Vec::new();
        let mut at = 0;
        if let Some(block) = self.open_block {
            at = self.close_block(line, 0, block, &mut tokens);
        }
        let mut plain_start = at;
        while at < line.len() {
            let rest = &line[at..];
            let Some((token, length)) = self.token_at(line, at, rest) else {
                at += rest.chars().next().map_or(1, char::len_utf8);
                continue;
            };
            if plain_start < at {
                tokens.push((Token::Plain, &line[plain_start..at]));
            }
            tokens.push((token, &line[at..at + length]));
            at += length;
            plain_start = at;
        }
        if plain_start < line.len() {
            tokens.push((Token::Plain, &line[plain_start..]));
        }
        tokens
    }

    fn token_at(&mut self, line: &str, at: usize, rest: &str) -> Option<(Token, usize)> {
        let language = self.language;
        if let Some(index) = language
            .blocks
            .iter()
            .position(|(open, ..)| rest.starts_with(open))
        {
            let mut tokens = Vec::new();
            let opening = language.blocks[index].0.len();
            let end = self.close_block(line, at + opening, index, &mut tokens);
            return Some((language.blocks[index].2, end - at));
        }
        if language
            .line_comments
            .iter()
            .any(|marker| rest.starts_with(marker))
        {
            return Some((Token::Comment, rest.len()));
        }
        let first = rest.chars().next()?;
        if language.quotes.contains(&first) {
            return Some((Token::Text, quoted_length(rest, first)));
        }
        let previous = line[..at].chars().next_back();
        let starts_word = previous.is_none_or(|character| !is_word(character));
        if first.is_ascii_digit() && starts_word {
            let length = rest.find(|character: char| !is_word(character) && character != '.');
            return Some((Token::Number, length.unwrap_or(rest.len())));
        }
        if !is_word(first) || !starts_word {
            return None;
        }
        let length = rest.find(|character: char| !is_word(character));
        let word = &rest[..length.unwrap_or(rest.len())];
        if language.keywords.contains(&word) {
            Some((Token::Keyword, word.len()))
        } else if language.types_capitalized && first.is_ascii_uppercase() {
            Some((Token::Type, word.len()))
        } else {
            Some((Token::Plain, word.len()))
        }
    }

    /// Ends the block `index` that is open at `from`: up to its closing marker, or to the end
    /// of the line, leaving it open for the next one. Returns where the block ends.
    fn close_block<'line>(
        &mut self,
        line: &'line str,
        from: usize,
        index: usize,
        tokens: &mut Vec<(Token, &'line str)>,
    ) -> usize {
        let (_, close, token) = self.language.blocks[index];
        let found = line[from..].find(close);
        self.open_block = found.is_none().then_some(index);
        let end = found.map_or(line.len(), |offset| from + offset + close.len());
        if from == 0 && end > 0 {
            tokens.push((token, &line[..end]));
        }
        end
    }
}

/// A line of code in color; plain words, and the whole line without a language, in `fallback`.
pub fn paint(
    painter: Painter,
    highlighter: Option<&mut Highlighter>,
    line: &str,
    fallback: Color,
) -> String {
    let Some(highlighter) = highlighter else {
        return painter.paint(fallback, line);
    };
    highlighter
        .tokens(line)
        .into_iter()
        .map(|(token, text)| match token {
            Token::Comment => painter.italic(Color::Dim, text),
            _ => painter.paint(token.color().unwrap_or(fallback), text),
        })
        .collect()
}

/// A diff line over its background, in color when the language is known, with the bytes in
/// `changed` on the brighter background.
pub fn paint_over(
    painter: Painter,
    highlighter: Option<&mut Highlighter>,
    line: &str,
    background: Color,
    changed: Option<Range<usize>>,
) -> String {
    let tokens = match highlighter {
        Some(highlighter) => highlighter.tokens(line),
        None => vec![(Token::Plain, line)],
    };
    let changed = changed.unwrap_or(0..0);
    let mut output = String::new();
    let mut start = 0;
    for (token, text) in tokens {
        let end = start + text.len();
        let mut cuts = vec![start, end];
        cuts.extend(
            [changed.start, changed.end]
                .into_iter()
                .filter(|cut| (start..end).contains(cut)),
        );
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let piece = &line[pair[0]..pair[1]];
            let strong = changed.contains(&pair[0]);
            output.push_str(&painter.over(token.color(), background, strong, piece));
        }
        start = end;
    }
    output
}

/// Where two versions of a line differ: the byte range in each between the start and the end
/// they share, or `None` when they share too little for the difference to help.
pub fn changed_ranges(old: &str, new: &str) -> Option<(Range<usize>, Range<usize>)> {
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(left, right)| left == right)
        .map(|(character, _)| character.len_utf8())
        .sum();
    let suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(|(left, right)| left == right)
        .map(|(character, _)| character.len_utf8())
        .sum();
    let shared = prefix + suffix;
    let longest = old.len().max(new.len());
    if longest == 0 || shared * 3 < longest || shared == longest {
        return None;
    }
    Some((prefix..old.len() - suffix, prefix..new.len() - suffix))
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// The length of a quoted string from its opening quote, escapes skipped; an unclosed one runs
/// to the end of the line.
fn quoted_length(text: &str, quote: char) -> usize {
    let mut escaped = false;
    for (index, character) in text.char_indices().skip(1) {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == quote {
            return index + character.len_utf8();
        }
    }
    text.len()
}

#[cfg(test)]
mod tests;
