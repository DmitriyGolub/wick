use super::*;

#[test]
fn edits_in_the_middle_of_unicode_text() {
    let mut editor = Editor::default();
    editor.insert("привет мир");
    editor.word_left();
    editor.insert("новый ");
    assert_eq!(editor.text(), "привет новый мир");
    editor.end();
    editor.delete_word_before();
    assert_eq!(editor.text(), "привет новый ");
    editor.home();
    editor.delete();
    assert_eq!(editor.text(), "ривет новый ");
}

#[test]
fn history_walks_back_and_returns_to_the_draft() {
    let mut editor = Editor::default();
    editor.insert("first");
    editor.submit();
    editor.insert("second");
    editor.submit();
    editor.submit();
    editor.insert("draft");
    editor.history_back();
    assert_eq!(editor.text(), "second");
    editor.history_back();
    editor.history_back();
    assert_eq!(editor.text(), "first");
    editor.history_forward();
    editor.history_forward();
    assert_eq!(editor.text(), "draft");
}

#[test]
fn search_finds_newest_match_then_older_ones() {
    let mut editor = Editor::default();
    for line in ["fix calc", "run tests", "fix readme"] {
        editor.insert(line);
        editor.submit();
    }
    editor.search_back();
    editor.search_type("fix");
    assert_eq!(editor.search_view().unwrap().1, "fix readme");
    editor.search_back();
    assert_eq!(editor.search_view().unwrap().1, "fix calc");
    editor.search_back();
    assert_eq!(editor.search_view().unwrap().1, "fix calc");
    editor.search_end(true);
    assert_eq!(editor.text(), "fix calc");
    assert!(!editor.is_searching());
}

#[test]
fn history_survives_a_restart_in_the_same_file() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("history/project.jsonl");
    let mut editor = Editor::with_history(file.clone());
    editor.insert("first\nwith a newline");
    editor.submit();
    editor.insert("second");
    editor.submit();
    let mut reopened = Editor::with_history(file);
    reopened.history_back();
    assert_eq!(reopened.text(), "second");
    reopened.history_back();
    assert_eq!(reopened.text(), "first\nwith a newline");
}

#[test]
fn killed_text_comes_back_with_yank() {
    let mut editor = Editor::default();
    editor.insert("one two three");
    editor.home();
    editor.delete_word_after();
    assert_eq!(editor.text(), " two three");
    editor.word_right();
    editor.delete_to_end();
    assert_eq!(editor.text(), " two");
    editor.home();
    editor.yank();
    assert_eq!(editor.text(), " three two");
}

#[test]
fn backslash_before_enter_becomes_a_newline() {
    let mut editor = Editor::default();
    editor.insert("first\\");
    assert!(editor.newline_after_backslash());
    editor.insert("second");
    assert_eq!(editor.text(), "first\nsecond");
    assert!(!editor.newline_after_backslash());
}

#[test]
fn pasted_carriage_returns_are_dropped() {
    let mut editor = Editor::default();
    editor.insert("a\r\nb");
    assert_eq!(editor.text(), "a\nb");
    assert_eq!(editor.cursor(), 3);
}

#[test]
fn long_paste_is_one_placeholder_until_submit() {
    let mut editor = Editor::default();
    let pasted = (1..=12).fold(String::new(), |text, number| {
        text + &format!("line {number}\r\n")
    });
    editor.insert("look: ");
    editor.paste(&pasted);
    editor.paste(&pasted);
    assert_eq!(editor.text(), "look: [Pasted 12 lines][Pasted 12 lines #2]");
    editor.backspace();
    assert_eq!(editor.text(), "look: [Pasted 12 lines]");
    let sent = editor.submit();
    assert!(sent.starts_with("look: line 1\nline 2\n"));
    assert_eq!(sent.lines().count(), 12);
    editor.paste("short\nish");
    assert_eq!(editor.text(), "short\nish");
}

#[test]
fn up_and_down_move_between_lines_before_history() {
    let mut editor = Editor::default();
    editor.insert("older");
    editor.submit();
    editor.insert("first line\nsecond\nthird line");
    assert!(editor.line_up());
    assert_eq!(editor.cursor(), "first line\nsecond".len());
    assert!(editor.line_up());
    assert_eq!(editor.cursor(), 6);
    assert!(!editor.line_up());
    assert!(editor.line_down());
    assert_eq!(editor.cursor(), "first line\nsecond".len());
    assert!(editor.line_down());
    assert!(!editor.line_down());
}

#[test]
fn undo_takes_back_one_word_or_cut_at_a_time() {
    let mut editor = Editor::default();
    for character in "fix the tests".chars() {
        editor.insert(&character.to_string());
    }
    editor.delete_word_before();
    assert_eq!(editor.text(), "fix the ");
    editor.undo();
    assert_eq!(editor.text(), "fix the tests");
    editor.undo();
    assert_eq!(editor.text(), "fix the ");
    editor.undo();
    assert_eq!(editor.text(), "fix ");
    editor.backspace();
    editor.backspace();
    editor.undo();
    assert_eq!(editor.text(), "fix ");
    editor.undo();
    editor.undo();
    assert_eq!(editor.text(), "");
}

#[test]
fn undo_keeps_at_most_fifty_steps_and_brings_back_a_paste() {
    let mut editor = Editor::default();
    for number in 0..60 {
        editor.insert(&format!("w{number} "));
    }
    for _ in 0..70 {
        editor.undo();
    }
    assert!(editor.text().starts_with("w0 "));
    editor.clear();
    editor.paste(&"x\n".repeat(20));
    editor.clear();
    editor.undo();
    assert_eq!(editor.expanded(), "x\n".repeat(20));
}

#[test]
fn a_cleared_draft_comes_back_with_up_but_is_not_saved() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("history.jsonl");
    let mut editor = Editor::with_history(file.clone());
    editor.insert("half written");
    editor.clear_to_history();
    assert!(editor.is_empty());
    editor.history_back();
    assert_eq!(editor.text(), "half written");
    assert!(!file.exists());
}

#[test]
fn put_before_joins_with_what_is_typed() {
    let mut editor = Editor::default();
    editor.put_before("queued");
    assert_eq!(editor.text(), "queued");
    editor.put_before("older");
    assert_eq!(editor.text(), "older\nqueued");
    assert!(!editor.on_first_line());
    editor.home();
    assert!(editor.on_first_line());
}
