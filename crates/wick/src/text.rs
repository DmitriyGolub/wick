//! Cutting text to the room it has on screen.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// `text` cut to `room` columns, an ellipsis marking the cut.
pub fn cut(text: &str, room: usize) -> String {
    if UnicodeWidthStr::width(text) <= room {
        return text.to_owned();
    }
    let mut used = 0;
    let mut kept = String::new();
    for character in text.chars() {
        used += UnicodeWidthChar::width(character).unwrap_or(0);
        if used + 1 > room {
            break;
        }
        kept.push(character);
    }
    kept + "…"
}

/// The end of `text` in `room` columns, for paths, whose last folders say the most.
pub fn cut_front(text: &str, room: usize) -> String {
    let reversed: String = text.chars().rev().collect();
    cut(&reversed, room).chars().rev().collect()
}

/// The first line of `text`, cut to `room` columns.
pub fn first_line(text: &str, room: usize) -> String {
    cut(text.lines().next().unwrap_or_default(), room)
}

/// `text` on one line, its runs of white space made single spaces, cut to `room` columns.
pub fn one_line(text: &str, room: usize) -> String {
    cut(&text.split_whitespace().collect::<Vec<_>>().join(" "), room)
}

/// A line in rows of at most `room` columns, wrapped at spaces; a line that fits stays as it
/// is. The rows after the first start under the value of a `label   value` line, else at the
/// line's own indent.
pub fn wrapped(line: &str, room: usize) -> Vec<String> {
    if UnicodeWidthStr::width(line) <= room {
        return vec![line.to_owned()];
    }
    let body = line.trim_start();
    let indent = line.len() - body.len();
    let hang = body
        .find("  ")
        .map(|at| at + body[at..].len() - body[at..].trim_start().len())
        .filter(|column| body[..*column].is_ascii() && *column <= room / 2)
        .map_or(indent, |column| indent + column);
    let first_room = room.saturating_sub(indent).max(8);
    let mut rows = crate::markdown::wrap_plain(body, first_room);
    let later = rows.split_off(1.min(rows.len())).join(" ");
    let first = rows.pop().unwrap_or_default();
    let first = first.trim_end();
    let rest = body.strip_prefix(first).map_or(later, str::to_owned);
    let mut shown = vec![format!("{}{first}", &line[..indent])];
    let rest = rest.trim();
    if !rest.is_empty() {
        let lead = " ".repeat(hang);
        for row in crate::markdown::wrap_plain(rest, room.saturating_sub(hang).max(8)) {
            shown.push(format!("{lead}{}", row.trim_end()));
        }
    }
    shown
}

/// Cuts a line with color codes to `width` visible columns so the live area never wraps.
pub fn fit(line: &str, width: usize) -> String {
    let mut output = String::with_capacity(line.len());
    let mut used = 0;
    let mut characters = line.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\x1b' {
            output.push(character);
            for code in characters.by_ref() {
                output.push(code);
                if code.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let character = if character.is_control() {
            ' '
        } else {
            character
        };
        let character_width = character.width().unwrap_or(0);
        if used + character_width > width.saturating_sub(1) {
            output.push('…');
            break;
        }
        used += character_width;
        output.push(character);
    }
    output.push_str("\x1b[0m");
    output
}

/// Visible width of text without color codes.
pub fn visible_width(text: &str) -> usize {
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

/// The characters of `line` without its colour codes.
pub fn visible_text(line: &str) -> String {
    let mut text = String::new();
    let mut in_escape = false;
    for character in line.chars() {
        match character {
            '\x1b' => in_escape = true,
            _ if in_escape => in_escape = !character.is_ascii_alphabetic(),
            _ => text.push(character),
        }
    }
    text
}

/// `1 file`, `3 files`: a count and its noun, plural when it is not one.
pub fn counted(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_to_the_room_with_an_ellipsis() {
        assert_eq!(cut("short", 10), "short");
        assert_eq!(cut("~/projects/wick", 8), "~/proje…");
        assert_eq!(cut("cargo test --workspace", 8), "cargo t…");
        assert_eq!(cut_front("~/projects/wick", 8), "…ts/wick");
        assert_eq!(UnicodeWidthStr::width(cut("修复测试修复", 7).as_str()), 7);
    }

    #[test]
    fn takes_the_first_line_or_joins_the_lines() {
        assert_eq!(
            first_line("Push the branch\nand more", 60),
            "Push the branch"
        );
        assert_eq!(one_line("Push  the\nbranch", 9), "Push the…");
    }

    #[test]
    fn a_long_line_wraps_at_its_indent() {
        assert_eq!(wrapped("  a  b", 10), ["  a  b"]);
        let rows = wrapped("  plan mode: wick reads and plans, changes nothing", 20);
        assert!(
            rows.iter()
                .all(|row| row.starts_with("  ") && row.width() <= 20)
        );
        assert_eq!(rows.join(" ").split_whitespace().count(), 8);
        let usage = wrapped("model    fake · 15.0k in · 80 out · 1 local · free", 30);
        assert_eq!(usage[0], "model    fake · 15.0k in · 80");
        assert!(usage[1..].iter().all(|row| row.starts_with("         ")));
    }

    #[test]
    fn a_long_word_breaks_without_spaces_put_in() {
        let path = format!(
            "/state/sessions/244e50a94d04/{}.jsonl",
            "20261221-115519-1306b".repeat(5)
        );
        let line = format!("session  {path}");
        let rows = wrapped(&line, 40);
        assert!(rows.iter().all(|row| row.width() <= 40), "{rows:?}");
        let joined: String = rows.iter().map(|row| row.trim()).collect();
        assert_eq!(joined, format!("session{path}"));
    }

    #[test]
    fn counts_in_the_singular_and_the_plural() {
        assert_eq!(counted(1, "file"), "1 file");
        assert_eq!(counted(3, "call"), "3 calls");
    }

    #[test]
    fn cuts_by_visible_width_and_keeps_colors() {
        let line = "\x1b[38;5;150mпривет\x1b[0m мир";
        assert_eq!(visible_width(line), 10);
        let cut = fit(line, 5);
        assert_eq!(visible_width(&cut), 5);
        assert!(cut.starts_with("\x1b[38;5;150mприв…"));
        assert_eq!(fit("a\nb", 10), "a b\x1b[0m");
        assert_eq!(visible_text("\x1b[1;31mred\x1b[0m"), "red");
    }

    #[test]
    fn wide_characters_count_twice() {
        assert_eq!(visible_width("修复"), 4);
        assert_eq!(visible_width(&fit("修复测试", 4)), 3);
    }
}
