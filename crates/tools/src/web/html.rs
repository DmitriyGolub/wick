//! A small, forgiving HTML tokenizer: tags with their attributes and text, nothing more.

use std::borrow::Cow;

/// Elements whose content is raw text that may contain `<` without starting a tag.
const RAW_TEXT: &[&str] = &["script", "style", "textarea", "xmp"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token<'html> {
    Start {
        name: String,
        attributes: Vec<(String, String)>,
    },
    End {
        name: String,
    },
    Text(&'html str),
}

impl Token<'_> {
    pub fn attribute<'token>(attributes: &'token [(String, String)], name: &str) -> &'token str {
        attributes
            .iter()
            .find(|(key, _)| key == name)
            .map_or("", |(_, value)| value.as_str())
    }
}

pub struct Tokens<'html> {
    html: &'html str,
    position: usize,
    raw_until: Option<String>,
}

pub fn tokens(html: &str) -> Tokens<'_> {
    Tokens {
        html,
        position: 0,
        raw_until: None,
    }
}

impl<'html> Iterator for Tokens<'html> {
    type Item = Token<'html>;

    fn next(&mut self) -> Option<Token<'html>> {
        if let Some(name) = self.raw_until.take()
            && let Some(text) = self.raw_text(&name)
        {
            return Some(text);
        }
        loop {
            let rest = self.html.get(self.position..)?;
            if rest.is_empty() {
                return None;
            }
            if !rest.starts_with('<') {
                let end = rest.find('<').unwrap_or(rest.len());
                self.position += end;
                return Some(Token::Text(&rest[..end]));
            }
            match self.markup(rest) {
                Markup::Token(token) => return Some(token),
                Markup::Skipped => {}
                Markup::Literal => {
                    self.position += 1;
                    return Some(Token::Text("<"));
                }
            }
        }
    }
}

enum Markup<'html> {
    Token(Token<'html>),
    Skipped,
    Literal,
}

impl<'html> Tokens<'html> {
    fn markup(&mut self, rest: &'html str) -> Markup<'html> {
        let bytes = rest.as_bytes();
        let next = bytes.get(1).copied().unwrap_or(b' ');
        if let Some(comment) = rest.strip_prefix("<!--") {
            self.position += comment.find("-->").map_or(rest.len(), |end| end + 7);
            return Markup::Skipped;
        }
        if next == b'!' || next == b'?' {
            self.position += rest.find('>').map_or(rest.len(), |end| end + 1);
            return Markup::Skipped;
        }
        if next == b'/' && bytes.get(2).is_some_and(u8::is_ascii_alphabetic) {
            let end = rest.find('>').map_or(rest.len(), |end| end + 1);
            let name = tag_name(&rest[2..]);
            self.position += end;
            return Markup::Token(Token::End { name });
        }
        if !next.is_ascii_alphabetic() {
            return Markup::Literal;
        }
        let name = tag_name(&rest[1..]);
        let (attributes, used) = attributes(&rest[1 + name.len()..]);
        self.position += 1 + name.len() + used;
        if RAW_TEXT.contains(&name.as_str()) {
            self.raw_until = Some(name.clone());
        }
        Markup::Token(Token::Start { name, attributes })
    }

    fn raw_text(&mut self, name: &str) -> Option<Token<'html>> {
        let rest = self.html.get(self.position..)?;
        let closing = format!("</{name}");
        let end = find_ignoring_case(rest, &closing).unwrap_or(rest.len());
        self.position += end;
        (end > 0).then(|| Token::Text(&rest[..end]))
    }
}

fn find_ignoring_case(haystack: &str, needle: &str) -> Option<usize> {
    let needle = needle.as_bytes();
    haystack
        .as_bytes()
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

fn tag_name(text: &str) -> String {
    let end = text
        .find(|character: char| {
            !(character.is_ascii_alphanumeric() || matches!(character, '-' | ':'))
        })
        .unwrap_or(text.len());
    text[..end].to_ascii_lowercase()
}

/// Reads attributes up to and including the closing `>`; returns them and the bytes used.
fn attributes(text: &str) -> (Vec<(String, String)>, usize) {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut position = 0;
    loop {
        while bytes
            .get(position)
            .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'/')
        {
            position += 1;
        }
        match bytes.get(position) {
            None => return (found, position),
            Some(b'>') => return (found, position + 1),
            Some(_) => {}
        }
        let start = position;
        while bytes
            .get(position)
            .is_some_and(|byte| !ends_attribute_name(*byte))
        {
            position += 1;
        }
        let key = text[start..position].to_ascii_lowercase();
        let mut value = String::new();
        if bytes.get(position) == Some(&b'=') {
            position += 1;
            let (raw, used) = attribute_value(&text[position..]);
            value = decode(raw).into_owned();
            position += used;
        }
        if !key.is_empty() {
            found.push((key, value));
        }
    }
}

fn ends_attribute_name(byte: u8) -> bool {
    byte.is_ascii_whitespace() || b"=>/".contains(&byte)
}

fn attribute_value(text: &str) -> (&str, usize) {
    if let Some(quote @ (b'"' | b'\'')) = text.as_bytes().first() {
        let inner = &text[1..];
        let end = inner.find(char::from(*quote)).unwrap_or(inner.len());
        (&inner[..end], (end + 2).min(text.len()))
    } else {
        let end = text
            .find(|character: char| character.is_ascii_whitespace() || character == '>')
            .unwrap_or(text.len());
        (&text[..end], end)
    }
}

/// Replaces character references such as `&amp;`, `&#39;` and `&#x2014;`.
pub fn decode(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return Cow::Borrowed(text);
    }
    let mut decoded = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        decoded.push_str(&rest[..start]);
        rest = &rest[start..];
        if let Some((character, used)) = reference(rest) {
            decoded.push(character);
            rest = &rest[used..];
        } else {
            decoded.push('&');
            rest = &rest[1..];
        }
    }
    decoded.push_str(rest);
    Cow::Owned(decoded)
}

fn reference(text: &str) -> Option<(char, usize)> {
    let end = text[1..]
        .find(|character: char| !character.is_ascii_alphanumeric() && character != '#')
        .map_or(text.len(), |end| end + 1);
    let name = &text[1..end];
    let used = if text[end..].starts_with(';') {
        end + 1
    } else {
        end
    };
    let character = match name.strip_prefix('#') {
        Some(number) => numeric(number)?,
        None => named(name)?,
    };
    Some((character, used))
}

fn numeric(number: &str) -> Option<char> {
    let code = match number.strip_prefix(['x', 'X']) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => number.parse().ok()?,
    };
    char::from_u32(code).filter(|character| *character != '\0')
}

fn named(name: &str) -> Option<char> {
    Some(match name {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" => '–',
        "mdash" => '—',
        "hellip" => '…',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "bull" => '•',
        "middot" => '·',
        "copy" => '©',
        "reg" => '®',
        "trade" => '™',
        "times" => '×',
        "divide" => '÷',
        "deg" => '°',
        "plusmn" => '±',
        "larr" => '←',
        "rarr" => '→',
        "uarr" => '↑',
        "darr" => '↓',
        "le" => '≤',
        "ge" => '≥',
        "ne" => '≠',
        "euro" => '€',
        "pound" => '£',
        "yen" => '¥',
        "sect" => '§',
        "para" => '¶',
        "shy" => '\u{ad}',
        "zwj" => '\u{200d}',
        "zwnj" => '\u{200c}',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_tags_attributes_and_text() {
        let found: Vec<Token> = tokens("<a HREF='/x?a=1&amp;b=2' class=link>go</a><br/>").collect();
        assert_eq!(
            found,
            [
                Token::Start {
                    name: "a".into(),
                    attributes: vec![
                        ("href".into(), "/x?a=1&b=2".into()),
                        ("class".into(), "link".into())
                    ]
                },
                Token::Text("go"),
                Token::End { name: "a".into() },
                Token::Start {
                    name: "br".into(),
                    attributes: vec![]
                },
            ]
        );
    }

    #[test]
    fn skips_comments_and_keeps_script_as_raw_text() {
        let found: Vec<Token> =
            tokens("<!-- <b>no</b> --><script>if (a < b) {}</script>x < y").collect();
        assert_eq!(found[1], Token::Text("if (a < b) {}"));
        assert_eq!(
            found[2],
            Token::End {
                name: "script".into()
            }
        );
        let text: String = found[3..]
            .iter()
            .filter_map(|token| match token {
                Token::Text(text) => Some(*text),
                _ => None,
            })
            .collect();
        assert_eq!(text, "x < y");
    }

    #[test]
    fn decodes_named_and_numeric_references() {
        assert_eq!(
            decode("a&amp;b &#39;c&#x27; &mdash; &bogus; &"),
            "a&b 'c' — &bogus; &"
        );
    }
}
