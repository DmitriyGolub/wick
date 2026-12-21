#[test]
fn links_become_hyperlinks_that_take_only_the_label_room() {
    let runs = super::spans_with(
        "see [the docs](https://example.com/a) and [x](not a url)",
        super::Look::Plain,
        true,
    );
    let painted = super::paint_spans(crate::style::Painter::plain(), &runs);
    assert_eq!(
        painted,
        "see \x1b]8;;https://example.com/a\x1b\\the docs\x1b]8;;\x1b\\ and [x](not a url)"
    );
    let lines = super::wrap_spans(&runs, 12);
    let first: String = lines[0]
        .iter()
        .filter(|(_, look)| *look != super::Look::Target)
        .map(|(text, _)| text.as_str())
        .collect();
    assert_eq!(first.trim_end(), "see the docs");
    let plain = super::spans_with("[a](https://b.c)", super::Look::Plain, false);
    assert_eq!(plain, [("[a](https://b.c)".to_owned(), super::Look::Plain)]);
}

#[test]
fn a_table_is_drawn_when_it_ends() {
    let painter = crate::style::Painter::plain();
    let mut markdown = super::Markdown::default();
    let mut lines = Vec::new();
    for line in [
        "| File | Change |",
        "|---|---|",
        "| `view.rs` | footer |",
        "done",
    ] {
        lines.extend(markdown.line(painter, line, 60));
    }
    assert_eq!(
        lines,
        [
            "File     Change",
            "───────────────",
            "view.rs  footer",
            "done"
        ]
    );
}

#[test]
fn a_table_too_wide_becomes_a_list() {
    let painter = crate::style::Painter::plain();
    let mut markdown = super::Markdown::default();
    markdown.line(painter, "| File | Change |", 20);
    markdown.line(
        painter,
        "| view.rs | adds the mode arrow to the footer |",
        20,
    );
    assert_eq!(
        markdown.finish(painter, 20),
        [
            "• File: view.rs ·",
            "  Change: adds the",
            "  mode arrow to the",
            "  footer"
        ]
    );
}

use super::*;

fn plain(lines: &[&str], width: usize) -> Vec<String> {
    let mut markdown = Markdown::default();
    let painter = Painter::plain();
    lines
        .iter()
        .flat_map(|line| markdown.line(painter, line, width))
        .collect()
}

#[test]
fn hides_markers_and_fences() {
    let shown = plain(
        &[
            "# Fix",
            "Use **bold** and `code`.",
            "```rust",
            "let x = 1;",
            "```",
        ],
        80,
    );
    assert_eq!(shown, ["Fix", "Use bold and code.", "▏ let x = 1;"]);
}

#[test]
fn list_items_hang_under_their_bullet() {
    let shown = plain(&["- one two three four five", "2. six seven"], 16);
    assert_eq!(shown, ["• one two three", "  four five", "2. six seven"]);
}

#[test]
fn unmatched_markers_stay_as_text() {
    assert_eq!(plain(&["2 * 3 and a ` tick"], 80), ["2 * 3 and a ` tick"]);
}

#[test]
fn hides_italic_and_strike_markers_but_not_lone_stars() {
    assert_eq!(
        plain(&["an *aside*, ~~old~~ and 2 * 3 * 4"], 80),
        ["an aside, old and 2 * 3 * 4"]
    );
    let runs = spans_with("*a* **b** ~~c~~", Look::Plain, false);
    let looks: Vec<Look> = runs.iter().map(|(_, look)| *look).collect();
    assert_eq!(
        looks,
        [
            Look::Italic,
            Look::Plain,
            Look::Bold,
            Look::Plain,
            Look::Struck
        ]
    );
}

#[test]
fn quotes_rules_and_tasks_have_their_own_marks() {
    let shown = plain(&["> said so", "---", "- [ ] open", "- [x] done"], 20);
    assert_eq!(shown, ["▎ said so", &"─".repeat(20), "☐ open", "☑ done"]);
}

#[test]
fn heading_levels_differ() {
    let runs = |line: &str| {
        let (level, title) = heading(line).unwrap();
        (level, title.to_owned())
    };
    assert_eq!(runs("# One"), (1, "One".to_owned()));
    assert_eq!(runs("### Three"), (3, "Three".to_owned()));
    assert!(heading("#hashtag").is_none());
}

#[test]
fn a_fence_tag_picks_the_highlighter() {
    let painter = Painter::plain();
    let mut markdown = Markdown::default();
    markdown.line(painter, "```python", 80);
    assert!(markdown.code.is_some());
    assert_eq!(
        markdown.line(painter, "x = 1  # one", 80),
        ["▏ x = 1  # one"]
    );
    markdown.line(painter, "```", 80);
    assert!(markdown.code.is_none());
    markdown.line(painter, "```", 80);
    assert!(markdown.code.is_none());
}

#[test]
fn a_painted_quote_bar_keeps_wrapped_lines_under_it() {
    let painter = crate::style::Painter::true_color();
    let mut markdown = super::Markdown::default();
    let lines = markdown.line(
        painter,
        "> a quoted line that is long enough to need wrapping",
        24,
    );
    assert!(lines.len() > 1);
    for line in &lines {
        assert!(super::visible_width(line) <= 24, "{line:?}");
    }
    assert!(super::visible_width(&lines[1]) < 24);
    assert!(lines[1].contains("▎ "));
}
