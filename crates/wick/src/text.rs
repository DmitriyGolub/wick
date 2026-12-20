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
}
