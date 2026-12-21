use super::*;
use crate::interactive::screen::visible_width;

fn item(text: &str, status: PlanStatus) -> PlanItem {
    PlanItem {
        text: text.into(),
        status,
    }
}

fn plan() -> Vec<PlanItem> {
    vec![
        item("read the code", PlanStatus::Done),
        item("run the tests", PlanStatus::Doing),
        item(
            "fix the bug in the parser that eats 日本語 names",
            PlanStatus::Pending,
        ),
    ]
}

#[test]
fn the_row_names_the_running_step_and_goes_when_all_are_done() {
    let painter = Painter::plain();
    let mut items = plan();
    assert_eq!(
        row_for(painter, &items, 80).as_deref(),
        Some("  Todos 1/3 ⎿ ◼ run the tests")
    );
    for item in &mut items {
        item.status = PlanStatus::Done;
    }
    assert_eq!(row_for(painter, &items, 80), None);
    assert_eq!(row_for(painter, &[], 80), None);
}

#[test]
fn the_row_never_passes_the_width() {
    let painter = Painter::plain();
    let items = vec![item(
        "translate 日本語のテキスト and keep every line short",
        PlanStatus::Doing,
    )];
    for width in [20, 40, 80, 160] {
        let row = row_for(painter, &items, width).unwrap();
        assert!(visible_width(&row) <= width, "{width}: {row}");
    }
}

#[test]
fn the_list_wraps_under_the_text_and_keeps_the_width() {
    let painter = Painter::plain();
    let lines = list_lines(painter, &plan(), 40);
    assert_eq!(lines[0], "  Todos · 1/3 done");
    assert_eq!(lines[1], "  ⎿ ☒ read the code");
    assert_eq!(lines[2], "    ◼ run the tests");
    assert!(lines[3].starts_with("    ☐ fix the bug"));
    assert!(lines[4].starts_with("      "), "{lines:?}");
    for width in [24, 40, 80, 160] {
        for line in list_lines(painter, &plan(), width) {
            assert!(visible_width(&line) <= width, "{width}: {line}");
        }
    }
}

#[test]
fn wrapping_breaks_at_spaces_counts_wide_characters_and_caps_the_rows() {
    assert_eq!(wrap("one two three", 7, 3), ["one two", "three"]);
    assert_eq!(wrap("日本語テキスト", 6, 3), ["日本語", "テキス", "ト"]);
    assert_eq!(wrap("aaaa bbbb cccc dddd", 4, 2), ["aaaa", "bbb…"]);
    assert_eq!(wrap("", 10, 3), [""]);
}
