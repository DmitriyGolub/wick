//! Text for a chat: HTML escaping, pieces under the message limit, one-line tool summaries and
//! what the agent is doing in words.

/// Telegram's limit for one message, in UTF-16 units after entities are parsed.
pub const MESSAGE_LIMIT: usize = 4096;
const SUMMARY_CHARS: usize = 80;
const PHASE_CHARS: usize = 48;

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
        let (end, next) = cut_point(rest, limit);
        pieces.push(rest[..end].to_owned());
        rest = &rest[next..];
    }
    pieces
}

/// Where the first piece ends and where the rest starts.
fn cut_point(text: &str, limit: usize) -> (usize, usize) {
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

/// `bash cargo test`: a tool and what it is called with, on one short line.
pub fn call_line(name: &str, summary: &str) -> String {
    format!("{name} {}", cut(summary, SUMMARY_CHARS))
        .trim_end()
        .to_owned()
}

/// `running cargo test`, `editing src/main.rs`: a tool call as what the agent does now.
pub fn phase(name: &str, summary: &str) -> String {
    let what = cut(summary, PHASE_CHARS);
    let doing = match name {
        "bash" => format!("running {what}"),
        "edit" => format!("editing {what}"),
        "write" => format!("writing {what}"),
        "read" | "ls" => format!("reading {what}"),
        "grep" | "glob" => format!("searching {what}"),
        "web_fetch" => format!("fetching {what}"),
        "web_search" => format!("searching the web for {what}"),
        "agent" => format!("a subagent works on {what}"),
        _ => format!("running {name} {what}"),
    };
    doing.trim_end().to_owned()
}

/// `34s`, `1m 12s`, `1h 3m`.
pub fn duration(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
    }
}

/// `text` on one line, at most `most` characters with `…` when it was longer.
pub fn cut(text: &str, most: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= most {
        return flat;
    }
    let mut short: String = flat.chars().take(most.saturating_sub(1)).collect();
    short.push('…');
    short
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
    fn a_call_line_stays_on_one_short_line() {
        assert_eq!(call_line("bash", "cargo test"), "bash cargo test");
        assert_eq!(call_line("read", ""), "read");
        let long = call_line("bash", &"x ".repeat(100));
        assert!(long.ends_with('…') && long.chars().count() < 100);
    }

    #[test]
    fn a_call_reads_as_what_the_agent_does() {
        assert_eq!(
            phase("bash", "cargo  test\n--all"),
            "running cargo test --all"
        );
        assert_eq!(phase("edit", "src/main.rs"), "editing src/main.rs");
        assert_eq!(phase("mcp__docs__find", ""), "running mcp__docs__find");
        assert_eq!(duration(72), "1m 12s");
        assert_eq!(duration(3720), "1h 2m");
        assert_eq!(cut("abcdef", 4), "abc…");
    }
}
