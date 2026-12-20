//! Text for a chat: HTML escaping, pieces under the message limit and one-line tool summaries.

/// Telegram's limit for one message, in UTF-16 units after entities are parsed.
pub const MESSAGE_LIMIT: usize = 4096;
const SUMMARY_CHARS: usize = 80;

/// `text` safe inside Telegram HTML: only `&`, `<` and `>` need entities outside a tag.
pub fn escape(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// `text` in pieces of at most `limit` UTF-16 units, as Telegram counts, cut after a line or a
/// word when the piece has one.
pub fn split(text: &str, limit: usize) -> Vec<String> {
    let mut pieces = Vec::new();
    let mut rest = text.trim_end();
    while !rest.trim().is_empty() {
        let (end, next) = cut(rest, limit);
        pieces.push(rest[..end].to_owned());
        rest = &rest[next..];
    }
    pieces
}

/// Where the first piece ends and where the rest starts.
fn cut(text: &str, limit: usize) -> (usize, usize) {
    let mut units = 0;
    let mut end = text.len();
    for (index, character) in text.char_indices() {
        units += character.len_utf16();
        if units > limit {
            end = index;
            break;
        }
    }
    if end == text.len() {
        return (end, end);
    }
    if end == 0 {
        let first = text.chars().next().map_or(0, char::len_utf8);
        return (first, first);
    }
    let window = &text[..end];
    match window.rfind('\n').or_else(|| window.rfind(' ')) {
        Some(space) if space > 0 => (space, space + 1),
        _ => (end, end),
    }
}

/// `✓ bash cargo test`: what ran, on one short line.
pub fn tool_line(name: &str, summary: &str, is_error: bool) -> String {
    let mark = if is_error { "✗" } else { "✓" };
    format!("{mark} {}", call_line(name, summary))
}

/// `bash cargo test`: a tool and what it is called with, on one short line.
pub fn call_line(name: &str, summary: &str) -> String {
    let flat = summary.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short: String = flat.chars().take(SUMMARY_CHARS).collect();
    if flat.chars().count() > SUMMARY_CHARS {
        short.push('…');
    }
    format!("{name} {short}").trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_what_html_would_read_as_markup() {
        assert_eq!(
            escape("if a < b && c > d { <b>x</b> }"),
            "if a &lt; b &amp;&amp; c &gt; d { &lt;b&gt;x&lt;/b&gt; }"
        );
        assert_eq!(escape("plain \"quotes\" stay"), "plain \"quotes\" stay");
    }

    #[test]
    fn splits_at_lines_and_counts_utf16_units() {
        let text = format!("{}\n{}", "a".repeat(4000), "b".repeat(200));
        let pieces = split(&text, MESSAGE_LIMIT);
        assert_eq!(pieces, ["a".repeat(4000), "b".repeat(200)]);
        let emoji = "😀".repeat(3000);
        let pieces = split(&emoji, MESSAGE_LIMIT);
        assert_eq!(pieces.len(), 2);
        assert!(
            pieces
                .iter()
                .all(|piece| piece.encode_utf16().count() <= MESSAGE_LIMIT)
        );
        assert_eq!(pieces.concat(), emoji);
        assert_eq!(split("one two three", 7), ["one", "two", "three"]);
        assert_eq!(split("  \n ", 10), Vec::<String>::new());
    }

    #[test]
    fn a_tool_line_stays_on_one_short_line() {
        assert_eq!(tool_line("bash", "cargo test", false), "✓ bash cargo test");
        assert_eq!(tool_line("read", "", true), "✗ read");
        let long = tool_line("bash", &"x ".repeat(100), false);
        assert!(long.ends_with('…') && long.chars().count() < 100);
    }
}
