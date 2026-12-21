use super::*;

#[test]
fn finds_the_indent_step_of_old() {
    assert_eq!(indent_unit(&["if a:", "  b", "  if c:", "    d"]), 2);
    assert_eq!(indent_unit(&["x"]), 4);
}

#[test]
fn reads_line_number_prefixes_only_with_their_mark() {
    assert_eq!(number_end("    12│code"), Some(9));
    assert_eq!(number_end("3→x"), Some(4));
    assert_eq!(number_end("12 apples"), None);
    assert!(without_line_numbers("  1│a\nb", "c").is_none());
}

#[test]
fn unescapes_only_known_sequences() {
    assert_eq!(unescape(r#"a\n\t\"b\" \d"#), "a\n\t\"b\" \\d");
    assert!(unescaped("plain", "x").is_none());
}

#[test]
fn several_loose_matches_are_all_replaced_with_all() {
    let Located::Found(replacements, _) = locate("  a\nb\n    a\n", "a", "c", true) else {
        unreachable!()
    };
    assert_eq!(replacements.len(), 2);
    let Located::Found(replacements, _) = locate(" a\n a\n", "a\n", "c\n", true) else {
        unreachable!()
    };
    assert_eq!(replacements.len(), 2);
}
