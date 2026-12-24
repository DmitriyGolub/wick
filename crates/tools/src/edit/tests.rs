use serde_json::json;

use super::*;

fn applied(text: &str, old: &str, new: &str) -> (String, &'static str) {
    let edited = apply(text, old, new, false).unwrap();
    (edited.text, edited.note)
}

#[test]
fn replaces_a_unique_match() {
    assert_eq!(applied("a\nb\nc\n", "b\n", "B\n").0, "a\nB\nc\n");
}

#[test]
fn refuses_ambiguous_match_with_line_numbers() {
    let error = apply("x\ny\nx\n", "x", "z", false).err().unwrap();
    assert!(error.contains("2 places (lines 1, 3)"), "{error}");
    assert_eq!(
        apply("x\ny\nx\n", "x", "z", true).ok().unwrap().text,
        "z\ny\nz\n"
    );
}

#[test]
fn matches_ignoring_trailing_spaces_and_says_so() {
    let (text, note) = applied(
        "fn a() {  \n  b();\n}\n",
        "fn a() {\n  b();\n",
        "fn a() {\n  c();\n",
    );
    assert_eq!(text, "fn a() {\n  c();\n}\n");
    assert!(note.contains("trailing"));
}

#[test]
fn matches_with_other_indentation_and_indents_new_like_the_file() {
    let file =
        "class A:\n    def f(self):\n        if x:\n            return 1\n        return 2\n";
    let (text, note) = applied(
        file,
        "if x:\n    return 1",
        "if x:\n    log()\n    return 3",
    );
    assert_eq!(
        text,
        "class A:\n    def f(self):\n        if x:\n            log()\n            return 3\n        return 2\n"
    );
    assert!(note.contains("indentation"), "{note}");
}

#[test]
fn matches_spaces_against_tabs_and_writes_tabs() {
    let file = "func main() {\n\tif ok {\n\t\tprintln(1)\n\t}\n}\n";
    let (text, _) = applied(
        file,
        "    if ok {\n        println(1)\n    }",
        "    if ok {\n        println(2)\n        println(3)\n    }",
    );
    assert_eq!(
        text,
        "func main() {\n\tif ok {\n\t\tprintln(2)\n\t\tprintln(3)\n\t}\n}\n"
    );
}

#[test]
fn an_ambiguous_loose_match_names_the_lines() {
    let error = apply("  a\n  b\n    a\n    b\n", "a\nb", "c", false)
        .err()
        .unwrap();
    assert!(error.contains("lines 1, 3"), "{error}");
}

#[test]
fn removes_line_numbers_copied_from_read() {
    let (text, note) = applied(
        "msg = 1\nprint(msg)\n",
        "     1│msg = 1\n     2│print(msg)",
        "     1│msg = 2\n     2│print(msg)",
    );
    assert_eq!(text, "msg = 2\nprint(msg)\n");
    assert!(note.contains("line numbers"), "{note}");
}

#[test]
fn unescapes_text_the_model_escaped_twice() {
    let (text, _) = applied(
        "msg = \"hi\"\nprint(msg)\n",
        "msg = \\\"hi\\\"\\nprint(msg)",
        "msg = \\\"bye\\\"\\nprint(msg)",
    );
    assert_eq!(text, "msg = \"bye\"\nprint(msg)\n");
}

#[test]
fn matches_curly_quotes_and_long_dashes() {
    let (text, note) = applied("say('it's — ok')\n", "say(‘it’s - ok’)", "say('fine')");
    assert_eq!(text, "say('fine')\n");
    assert!(note.contains("quote"), "{note}");
}

#[test]
fn missing_text_shows_the_closest_lines() {
    let mut file = String::new();
    for number in 1..=30 {
        let _ = writeln!(file, "def handler_{number}(request):");
        let _ = writeln!(file, "    return respond(request, {number})");
    }
    let error = apply(
        &file,
        "def handler_17(req):\n    return respond(req, 17)",
        "x",
        false,
    )
    .err()
    .unwrap();
    assert!(error.contains("lines 33-34"), "{error}");
    assert!(error.contains("    33│def handler_17(request):"), "{error}");
    let error = apply("one\ntwo\n", "something else entirely", "x", false)
        .err()
        .unwrap();
    assert!(error.contains("nothing in the file is close"), "{error}");
}

#[test]
fn diff_shows_only_changed_lines_with_their_numbers() {
    let original = "a\nb\nc\nd\n";
    let edited = apply(original, "b\nc\nd", "b\nC\nd", false).ok().unwrap();
    assert_eq!(diff(original, &edited), "     3 -c\n     3 +C\n");
    let edited = apply("x\n\ty\n", "  y", "  z", false).ok().unwrap();
    assert_eq!(diff("x\n\ty\n", &edited), "     2 -\ty\n     2 +\tz\n");
}

fn setup(content: &str) -> (tempfile::TempDir, ToolContext) {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(directory.path().join("a.txt"), content).unwrap();
    let context = ToolContext::new(
        directory.path().to_path_buf(),
        directory.path().join("spill"),
    );
    (directory, context)
}

#[test]
fn a_file_changed_since_read_is_edited_when_old_is_still_there_once() {
    let (directory, context) = setup("one\ntwo\n");
    context.remember_read(&directory.path().join("a.txt"));
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(directory.path().join("a.txt"), "zero\none\ntwo\n").unwrap();
    let output = run(
        &json!({"path": "a.txt", "old": "two", "new": "2"}),
        &context,
    );
    assert!(output.text.contains("changes were kept"), "{}", output.text);
    assert!(output.text.contains("     3 +2"), "{}", output.text);
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(directory.path().join("a.txt"), "zero\n").unwrap();
    let output = run(
        &json!({"path": "a.txt", "old": "one", "new": "1"}),
        &context,
    );
    assert!(
        output.is_error && output.text.contains("changed since"),
        "{}",
        output.text
    );
}

#[test]
fn several_edits_in_one_call_or_a_missing_file_say_what_to_do() {
    let (_directory, context) = setup("x\n");
    let output = run(&json!({"path": "a.txt", "edits": []}), &context);
    assert!(
        output.text.contains("one call per change"),
        "{}",
        output.text
    );
    let output = run(&json!({"path": "b.txt", "old": "x", "new": "y"}), &context);
    assert_eq!(output.text, "b.txt does not exist; use write to create it");
}

#[test]
fn an_edit_that_changes_nothing_is_an_error() {
    let (directory, context) = setup("a  \nb\n");
    context.remember_read(&directory.path().join("a.txt"));
    let output = run(&json!({"path": "a.txt", "old": "b", "new": "b"}), &context);
    assert!(
        output.is_error && output.text.contains("nothing changed"),
        "{}",
        output.text
    );
    let output = run(
        &json!({"path": "a.txt", "old": "a\nb", "new": "a  \nb"}),
        &context,
    );
    assert!(
        output.is_error && output.text.contains("nothing changed"),
        "{}",
        output.text
    );
}

#[test]
fn replacing_most_of_a_long_file_suggests_write() {
    let lines = (1..=12).fold(String::new(), |text, number| {
        text + &format!("line {number}\n")
    });
    let (directory, context) = setup(&lines);
    context.remember_read(&directory.path().join("a.txt"));
    let output = run(
        &json!({"path": "a.txt", "old": lines.trim_end(), "new": "short"}),
        &context,
    );
    assert!(output.text.contains("write it whole"), "{}", output.text);
    let output = run(
        &json!({"path": "a.txt", "old": "short", "new": "shorter"}),
        &context,
    );
    assert!(!output.text.contains("write it whole"), "{}", output.text);
}
