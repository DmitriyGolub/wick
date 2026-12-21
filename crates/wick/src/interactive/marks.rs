//! Marks in the input as it is typed: a `/command` that exists, `@path` mentions, the `!` of a
//! shell line and the placeholders of pasted pictures and text, each in its own color.

use crate::style::{Color, Painter};

/// One row of the input in color; `known` says whether a `/name` at the start runs something.
pub fn paint_row(painter: Painter, row: &str, first: bool, known: impl Fn(&str) -> bool) -> String {
    let mut output = String::with_capacity(row.len());
    let mut rest = row;
    if first {
        if let Some(command) = rest.strip_prefix('!') {
            output.push_str(&painter.paint(Color::Flame, "!"));
            rest = command;
        } else if rest.starts_with('/') {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            let name = &rest[..end];
            let color = if known(name) { Color::Leaf } else { Color::Dim };
            output.push_str(&painter.paint(color, name));
            rest = &rest[end..];
        }
    }
    while !rest.is_empty() {
        let mention = rest
            .match_indices('@')
            .map(|(index, _)| index)
            .find(|index| *index == 0 || rest[..*index].ends_with(char::is_whitespace));
        let placeholder = rest.find("[Image #").or_else(|| rest.find("[Pasted "));
        let next = match (mention, placeholder) {
            (Some(at), Some(open)) => at.min(open),
            (Some(at), None) => at,
            (None, Some(open)) => open,
            (None, None) => break,
        };
        output.push_str(&rest[..next]);
        rest = &rest[next..];
        let (end, color) = if rest.starts_with('@') {
            (
                rest.find(char::is_whitespace).unwrap_or(rest.len()),
                Color::Added,
            )
        } else {
            (
                rest.find(']').map_or(rest.len(), |close| close + 1),
                Color::Amber,
            )
        };
        output.push_str(&painter.paint(color, &rest[..end]));
        rest = &rest[end..];
    }
    output.push_str(rest);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_painter_leaves_the_text_as_typed() {
        let row = "/model fast @src/main.rs [Image #1] a@b.c";
        assert_eq!(paint_row(Painter::plain(), row, true, |_| true), row);
        assert_eq!(paint_row(Painter::plain(), "!ls", true, |_| false), "!ls");
    }
}
