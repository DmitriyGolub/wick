use super::*;

fn call(name: &str, arguments: &str) -> PendingCall {
    PendingCall {
        id: "1".into(),
        name: name.into(),
        arguments: arguments.into(),
    }
}

fn results(text: &str, is_error: bool) -> Message {
    Message {
        role: wick_wire::Role::User,
        content: vec![ContentBlock::ToolResult {
            call_id: "1".into(),
            content: vec![ContentBlock::Text { text: text.into() }],
            is_error,
        }],
    }
}

#[test]
fn the_same_call_with_the_same_result_warns_then_stops() {
    let mut guard = LoopGuard::new(LoopLimits::default());
    let build = [call("bash", r#"{"command":"npm run build"}"#)];
    let failed = results("error TS2307", true);
    assert_eq!(guard.after_calls(&build, &failed), Verdict::Fine);
    assert_eq!(guard.after_calls(&build, &failed), Verdict::Fine);
    let Verdict::Warn(pattern) = guard.after_calls(&build, &failed) else {
        panic!("no warning on the third repeat");
    };
    assert!(
        pattern.contains("`bash` call") && pattern.contains("3 times"),
        "{pattern}"
    );
    assert!(matches!(
        guard.after_calls(&build, &failed),
        Verdict::Stop(_)
    ));
}

#[test]
fn writing_the_same_file_again_does_not_count_as_progress() {
    let mut guard = LoopGuard::new(LoopLimits::default());
    let write = [call(
        "write",
        r#"{"path":"src/input.ts","content":"import x from '../world'"}"#,
    )];
    let written = results("overwrote src/input.ts (84 lines)", false);
    for _ in 0..2 {
        assert_eq!(guard.after_calls(&write, &written), Verdict::Fine);
    }
    assert!(matches!(
        guard.after_calls(&write, &written),
        Verdict::Warn(_)
    ));
    assert!(matches!(
        guard.after_calls(&write, &written),
        Verdict::Stop(_)
    ));
}

#[test]
fn a_repeat_with_another_result_or_reordered_keys_is_judged_by_content() {
    let mut guard = LoopGuard::new(LoopLimits::default());
    let test = [call("bash", r#"{"command":"npm test","cwd":"."}"#)];
    let reordered = [call("bash", r#"{"cwd":".","command":"npm test"}"#)];
    assert_eq!(
        guard.after_calls(&test, &results("1 failed", true)),
        Verdict::Fine
    );
    assert_eq!(
        guard.after_calls(&reordered, &results("2 failed", true)),
        Verdict::Fine
    );
    assert_eq!(
        guard.after_calls(&test, &results("passed", false)),
        Verdict::Fine
    );
    assert_eq!(
        guard.after_calls(&reordered, &results("1 failed", true)),
        Verdict::Fine
    );
    assert!(matches!(
        guard.after_calls(&test, &results("1 failed", true)),
        Verdict::Warn(_)
    ));
}

#[test]
fn steps_without_a_change_or_new_output_count_as_idle() {
    let limits = LoopLimits {
        idle_steps: 3,
        ..LoopLimits::default()
    };
    let mut guard = LoopGuard::new(limits);
    let reads = [
        call("read", r#"{"path":"a"}"#),
        call("read", r#"{"path":"b"}"#),
    ];
    let seen = Message {
        role: wick_wire::Role::User,
        content: [
            results("same", false).content,
            results("same", false).content,
        ]
        .concat(),
    };
    assert_eq!(
        guard.after_calls(&reads[..1], &results("same", false)),
        Verdict::Fine
    );
    let edit = [call("edit", r#"{"path":"a","old":"x","new":"y"}"#)];
    assert_eq!(
        guard.after_calls(&edit, &results("same", false)),
        Verdict::Fine
    );
    assert_eq!(guard.after_calls(&reads, &seen), Verdict::Fine);
    let other = [call("read", r#"{"path":"c"}"#)];
    assert_eq!(
        guard.after_calls(&other, &results("same", false)),
        Verdict::Fine
    );
    let last = [call("read", r#"{"path":"d"}"#)];
    let Verdict::Warn(pattern) = guard.after_calls(&last, &results("same", false)) else {
        panic!("no warning after three idle steps");
    };
    assert!(pattern.contains("3 steps changed no file"), "{pattern}");
}

#[test]
fn a_reply_that_says_one_line_again_and_again_is_caught() {
    let mut lines = RepeatedLines::new(3);
    assert_eq!(lines.feed("}\n}\n}\n}\n"), None);
    assert_eq!(
        lines.feed("Let me check the build output again.\nLet me check"),
        None
    );
    assert_eq!(lines.feed(" the build output again.\n"), None);
    assert_eq!(
        lines
            .feed("Let me check the build output again.\n")
            .as_deref(),
        Some("Let me check the build output again.")
    );
    assert_eq!(
        RepeatedLines::new(0).feed("same line, long enough\n".repeat(50).as_str()),
        None
    );
}

#[test]
fn the_note_rides_on_the_last_result() {
    let mut message = results("exit 2", true);
    add_note(&mut message, &note_for_model("the same thing"));
    let ContentBlock::ToolResult { content, .. } = &message.content[0] else {
        panic!("not a result");
    };
    assert_eq!(content.len(), 2);
    let ContentBlock::Text { text } = &content[1] else {
        panic!("no note");
    };
    assert!(
        text.contains("[wick: the same thing. Doing the same again"),
        "{text}"
    );
}

#[test]
fn many_changes_without_a_plan_ask_for_one_once() {
    let mut guard = LoopGuard::new(LoopLimits::default());
    for index in 0..PLAN_AFTER_CHANGES {
        let write = [call("write", &format!(r#"{{"path":"f{index}.ts"}}"#))];
        guard.after_calls(&write, &results(&format!("created f{index}.ts"), false));
        let expected = (index + 1 == PLAN_AFTER_CHANGES).then_some(PLAN_NOTE);
        assert_eq!(guard.plan_note(), expected, "after {} changes", index + 1);
    }
    assert_eq!(guard.plan_note(), None);
    let mut planned = LoopGuard::new(LoopLimits::default());
    planned.after_calls(&[call("plan", "{}")], &results("plan set", false));
    for index in 0..PLAN_AFTER_CHANGES {
        let write = [call("write", &format!(r#"{{"path":"g{index}.ts"}}"#))];
        planned.after_calls(&write, &results(&format!("created g{index}.ts"), false));
    }
    assert_eq!(planned.plan_note(), None);
}
