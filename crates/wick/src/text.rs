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
    let rest = rows.split_off(1.min(rows.len())).join(" ");
    let mut shown: Vec<String> = rows
        .into_iter()
        .map(|row| format!("{}{}", &line[..indent], row.trim_end()))
        .collect();
    let rest = rest.trim();
    if !rest.is_empty() {
        let lead = " ".repeat(hang);
        for row in crate::markdown::wrap_plain(rest, room.saturating_sub(hang).max(8)) {
            shown.push(format!("{lead}{}", row.trim_end()));
        }
    }
    shown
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
}
