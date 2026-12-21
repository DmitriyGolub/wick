//! The model's markdown as Telegram HTML: code blocks in `<pre>`, inline code, bold, italic,
//! links and headings, in messages under the length limit with every tag closed.

use super::text::{escape, split};

/// One line of the answer, or a whole fenced code block.
enum Segment {
    Line(String),
    Code {
        language: String,
        lines: Vec<String>,
    },
    Table(Vec<String>),
}

/// The answer as HTML messages, each at most `limit` UTF-16 units of visible text.
pub fn pieces(markdown: &str, limit: usize) -> Vec<String> {
    let mut packer = Packer {
        limit,
        pieces: Vec::new(),
        current: String::new(),
        units: 0,
    };
    for segment in segments(markdown) {
        match segment {
            Segment::Line(line) => packer.line(&line),
            Segment::Code { language, lines } => packer.code(&language, &lines),
            Segment::Table(lines) => packer.code("", &lines),
        }
    }
    packer.finish()
}

fn segments(markdown: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut lines = markdown.lines().peekable();
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        if let Some(fence) = ["```", "~~~"]
            .into_iter()
            .find(|fence| trimmed.starts_with(fence))
        {
            let language = trimmed[fence.len()..].trim().to_owned();
            let mut code = Vec::new();
            for line in lines.by_ref() {
                if line.trim_start().starts_with(fence) {
                    break;
                }
                code.push(line.to_owned());
            }
            segments.push(Segment::Code {
                language,
                lines: code,
            });
        } else if trimmed.starts_with('|') {
            let mut table = vec![line.to_owned()];
            while let Some(row) = lines.next_if(|row| row.trim_start().starts_with('|')) {
                table.push(row.to_owned());
            }
            segments.push(Segment::Table(table));
        } else {
            segments.push(Segment::Line(line.to_owned()));
        }
    }
    segments
}

struct Packer {
    limit: usize,
    pieces: Vec<String>,
    current: String,
    units: usize,
}

impl Packer {
    fn line(&mut self, line: &str) {
        let visible = units(line);
        if visible > self.limit {
            for part in split(line, self.limit) {
                self.push(&escape(&part), units(&part));
            }
            return;
        }
        self.push(&block_line(line), visible);
    }

    /// A code block, cut into several blocks when it does not fit one message.
    fn code(&mut self, language: &str, lines: &[String]) {
        let open = if language.is_empty() {
            "<pre>".to_owned()
        } else {
            format!("<pre><code class=\"language-{}\">", escape(language))
        };
        let close = if language.is_empty() {
            "</pre>"
        } else {
            "</code></pre>"
        };
        let mut block = String::new();
        let mut block_units = 0;
        let limit = self.limit;
        for line in lines
            .iter()
            .flat_map(|line| split_keeping_blank(line, limit))
        {
            let mut line_units = units(&line) + usize::from(!block.is_empty());
            let separator = usize::from(!self.current.is_empty());
            if self.units + separator + block_units + line_units > self.limit {
                if !block.is_empty() {
                    self.push(&format!("{open}{block}{close}"), block_units);
                    block.clear();
                    block_units = 0;
                }
                self.flush();
                line_units = units(&line);
            }
            if !block.is_empty() {
                block.push('\n');
            }
            block.push_str(&escape(&line));
            block_units += line_units;
        }
        if !block.is_empty() {
            self.push(&format!("{open}{block}{close}"), block_units);
        }
    }

    fn push(&mut self, html: &str, visible: usize) {
        let separator = usize::from(!self.current.is_empty());
        if self.units + separator + visible > self.limit {
            self.flush();
        }
        if !self.current.is_empty() {
            self.current.push('\n');
            self.units += 1;
        }
        self.current.push_str(html);
        self.units += visible;
    }

    fn flush(&mut self) {
        let piece = std::mem::take(&mut self.current);
        self.units = 0;
        if !piece.trim().is_empty() {
            self.pieces.push(piece.trim_end().to_owned());
        }
    }

    fn finish(mut self) -> Vec<String> {
        self.flush();
        self.pieces
    }
}

fn split_keeping_blank(line: &str, limit: usize) -> Vec<String> {
    let parts = split(line, limit.saturating_sub(1).max(1));
    if parts.is_empty() {
        vec![String::new()]
    } else {
        parts
    }
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

/// One line outside a code block: a heading in bold, a list item with a bullet, a quote.
fn block_line(line: &str) -> String {
    let trimmed = line.trim_start();
    let hashes = trimmed
        .chars()
        .take_while(|character| *character == '#')
        .count();
    if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
        return format!("<b>{}</b>", inline(trimmed[hashes..].trim()));
    }
    let indent = &line[..line.len() - trimmed.len()];
    for bullet in ["- ", "* ", "+ "] {
        if let Some(item) = trimmed.strip_prefix(bullet) {
            return format!("{indent}• {}", inline(item));
        }
    }
    if let Some(quote) = trimmed.strip_prefix("> ") {
        return format!("<blockquote>{}</blockquote>", inline(quote));
    }
    if trimmed
        .chars()
        .all(|character| matches!(character, '-' | '*' | '_'))
        && trimmed.len() >= 3
    {
        return "──────".to_owned();
    }
    inline(line)
}

/// Inline marks on one line; a mark without its closing pair stays as typed.
pub fn inline(line: &str) -> String {
    let mut html = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(character) = rest.chars().next() {
        if let Some((tagged, used)) = span(rest) {
            html.push_str(&tagged);
            rest = &rest[used..];
            continue;
        }
        html.push_str(&escape(&character.to_string()));
        rest = &rest[character.len_utf8()..];
    }
    html
}

/// The marked span that starts `text`, as HTML, and how many bytes it took.
fn span(text: &str) -> Option<(String, usize)> {
    if let Some(inner) = text.strip_prefix('`') {
        let end = inner.find('`')?;
        return Some((format!("<code>{}</code>", escape(&inner[..end])), end + 2));
    }
    if text.starts_with('[') {
        return link(text);
    }
    for (mark, tag) in [("**", "b"), ("~~", "s"), ("*", "i")] {
        if let Some(inner) = text.strip_prefix(mark) {
            if inner.starts_with(char::is_whitespace) || inner.starts_with(mark) {
                return None;
            }
            let end = inner.find(mark).filter(|end| *end > 0)?;
            if inner[..end].ends_with(char::is_whitespace) {
                return None;
            }
            let body = inline(&inner[..end]);
            return Some((format!("<{tag}>{body}</{tag}>"), end + 2 * mark.len()));
        }
    }
    None
}

/// `[text](https://…)` as a link; other targets stay as typed.
fn link(text: &str) -> Option<(String, usize)> {
    let close = text.find("](")?;
    let label = &text[1..close];
    let after = &text[close + 2..];
    let end = after.find(')')?;
    let target = &after[..end];
    if !(target.starts_with("https://") || target.starts_with("http://")) || label.is_empty() {
        return None;
    }
    let href = escape(target).replace('"', "&quot;");
    Some((
        format!("<a href=\"{href}\">{}</a>", inline(label)),
        close + 2 + end + 1,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::text::MESSAGE_LIMIT;

    fn visible(html: &str) -> String {
        let mut shown = String::new();
        let mut inside = false;
        for character in html.chars() {
            match character {
                '<' => inside = true,
                '>' if inside => inside = false,
                other if !inside => shown.push(other),
                _ => {}
            }
        }
        shown
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&amp;", "&")
    }

    #[test]
    fn marks_become_tags_and_the_rest_is_escaped() {
        assert_eq!(
            inline("run `a < b` **now** and *then* [docs](https://x.io/?a=1&b=2)"),
            "run <code>a &lt; b</code> <b>now</b> and <i>then</i> <a href=\"https://x.io/?a=1&amp;b=2\">docs</a>"
        );
        assert_eq!(
            inline("2 * 3 * 4 and snake_case_name"),
            "2 * 3 * 4 and snake_case_name"
        );
        assert_eq!(inline("**open bold"), "**open bold");
        assert_eq!(inline("[x](javascript:alert)"), "[x](javascript:alert)");
    }

    #[test]
    fn code_blocks_headings_and_lists_keep_their_shape() {
        let markdown = "# Plan\n- one\n```rust\nfn main() { a < b }\n```\n> note";
        assert_eq!(
            pieces(markdown, MESSAGE_LIMIT),
            [
                "<b>Plan</b>\n• one\n<pre><code class=\"language-rust\">fn main() { a &lt; b }</code></pre>\n<blockquote>note</blockquote>"
            ]
        );
        let unclosed = pieces("```\nstill streaming", MESSAGE_LIMIT);
        assert_eq!(unclosed, ["<pre>still streaming</pre>"]);
    }

    #[test]
    fn a_long_code_block_is_cut_into_closed_blocks_under_the_limit() {
        let code: Vec<String> = (0..900)
            .map(|number| format!("line {number} <x>"))
            .collect();
        let markdown = format!("intro\n```\n{}\n```\nouttro", code.join("\n"));
        let pieces = pieces(&markdown, MESSAGE_LIMIT);
        assert!(pieces.len() >= 3, "{}", pieces.len());
        for piece in &pieces {
            assert!(visible(piece).encode_utf16().count() <= MESSAGE_LIMIT);
            assert_eq!(
                piece.matches("<pre>").count(),
                piece.matches("</pre>").count()
            );
        }
        let shown: String = pieces.iter().map(|piece| visible(piece)).collect();
        assert_eq!(shown.matches("<x>").count(), 900);
    }
}
