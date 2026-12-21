use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::fake_telegram::{FakeTelegram, WAIT};
use super::tests::{PAIRED, start};
use super::*;

const PROMPT_MESSAGE: i64 = 55;
const ANSWER: &str = "Fixed it.\n\n```rust\nfn main() { a < b }\n```\n\n**All** tests pass.";

/// The reactions put on the prompt, in order.
fn reactions(fake: &FakeTelegram) -> Vec<String> {
    fake.calls_to("setMessageReaction")
        .iter()
        .filter(|body| body["message_id"] == PROMPT_MESSAGE)
        .map(|body| body["reaction"][0]["emoji"].as_str().unwrap().to_owned())
        .collect()
}

fn wait_until(done: impl Fn() -> bool) {
    let started = Instant::now();
    while !done() && started.elapsed() < WAIT * 2 {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(done(), "timed out");
}

/// A turn of `steps` tool calls and an answer streamed in pieces, as the interface sends it.
fn run_turn(remote: &mut Remote, steps: usize, problem: Option<&str>) {
    remote.prompt_received("fix the tests", PROMPT_MESSAGE, false);
    remote.turn_started("fix the tests");
    for step in 0..steps {
        remote.tool_started("bash", "cargo test");
        std::thread::sleep(Duration::from_millis(150));
        remote.tool_done("bash", "cargo test", "output", step == 3);
        remote.usage(1000 * step as u64, "12%".into(), Some("$0.03".into()));
    }
    for piece in ANSWER.split_inclusive(' ') {
        remote.text(piece);
        std::thread::sleep(Duration::from_millis(150));
    }
    remote.turn_end(problem);
}

fn texts(calls: &[Value]) -> Vec<String> {
    calls
        .iter()
        .map(|body| body["text"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_ten_step_turn_is_one_status_and_one_answer_edited_at_most_once_a_second() {
    let fake = FakeTelegram::default();
    let (mut remote, _incoming) = start(&fake, Some(PAIRED));
    run_turn(&mut remote, 10, None);
    wait_until(|| reactions(&fake).len() == 2);
    let sent = texts(&fake.calls_to("sendMessage"));
    assert!(sent.len() <= 3, "{sent:#?}");
    assert_eq!(sent.len(), 2, "{sent:#?}");
    assert!(
        sent[1].contains("<pre><code class=\"language-rust\">fn main() { a &lt; b }</code></pre>")
    );
    assert!(sent[1].contains("<b>All</b> tests pass."));
    let edits = texts(&fake.calls_to("editMessageText"));
    let summary = edits.last().unwrap();
    assert!(summary.starts_with("✓ 10 steps · 1 failed · "), "{summary}");
    assert!(summary.ends_with(" · $0.03"), "{summary}");
    assert!(edits.iter().any(|edit| edit.contains("✗ bash cargo test")));
    assert_eq!(reactions(&fake), ["👀", "👍"]);
    assert_ne!(fake.calls_to("sendMessageDraft"), Vec::<Value>::new());
    let mut times = fake.times_of(&["editMessageText", "sendMessageDraft"]);
    times.sort();
    for pair in times.windows(2) {
        let gap = pair[1] - pair[0];
        assert!(gap >= Duration::from_millis(900), "two edits {gap:?} apart");
    }
    eprintln!(
        "a 10-step turn: {} messages, {} edits, {} drafts",
        sent.len(),
        edits.len(),
        fake.calls_to("sendMessageDraft").len()
    );
}

#[test]
fn without_drafts_the_answer_streams_into_one_message_edited_in_place() {
    let fake = FakeTelegram::default();
    fake.refuse_drafts.store(true, Ordering::Relaxed);
    let (mut remote, _incoming) = start(&fake, Some(PAIRED));
    run_turn(&mut remote, 3, None);
    wait_until(|| reactions(&fake).len() == 2);
    let sent = texts(&fake.calls_to("sendMessage"));
    assert_eq!(sent.len(), 2, "{sent:#?}");
    let edits = texts(&fake.calls_to("editMessageText"));
    assert!(edits.last().unwrap().contains("<b>All</b> tests pass."));
    let mut times = fake.times_of(&["editMessageText"]);
    times.sort();
    for pair in times.windows(2) {
        assert!(pair[1] - pair[0] >= Duration::from_millis(900));
    }
}

#[test]
fn a_quick_answer_without_steps_is_one_message() {
    let fake = FakeTelegram::default();
    let (mut remote, _incoming) = start(&fake, Some(PAIRED));
    run_turn(&mut remote, 0, None);
    wait_until(|| reactions(&fake).len() == 2);
    let sent = texts(&fake.calls_to("sendMessage"));
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert!(sent[0].starts_with("Fixed it."));
}

#[test]
fn a_failed_turn_says_why_in_the_summary_and_reacts_with_a_thumb_down() {
    let fake = FakeTelegram::default();
    let (mut remote, _incoming) = start(&fake, Some(PAIRED));
    run_turn(&mut remote, 2, Some("the model stopped answering"));
    wait_until(|| reactions(&fake).len() == 2);
    let edits = texts(&fake.calls_to("editMessageText"));
    assert!(
        edits
            .last()
            .unwrap()
            .starts_with("✗ the model stopped answering · 2 steps · ")
    );
    assert_eq!(reactions(&fake), ["👀", "👎"]);
}

#[test]
fn a_very_long_answer_comes_as_its_start_and_a_file() {
    let fake = FakeTelegram::default();
    let (mut remote, _incoming) = start(&fake, Some(PAIRED));
    remote.turn_started("write a lot");
    remote.text(&"word ".repeat(4000));
    remote.turn_end(None);
    let documents = fake.wait_for("sendDocument", 1);
    let form = documents[0]["multipart"].as_str().unwrap();
    assert!(form.contains("filename=\"answer.md\""));
    assert_eq!(form.matches("word").count(), 4000);
    let sent = texts(&fake.calls_to("sendMessage"));
    assert_eq!(sent.len(), 1);
    assert!(sent[0].ends_with("<i>… the whole answer is in the file below</i>"));
    assert!(sent[0].encode_utf16().count() < 4200);
}

#[test]
fn a_long_diff_in_a_question_is_cut_and_sent_whole_as_a_file() {
    let fake = FakeTelegram::default();
    let (mut remote, _incoming) = start(&fake, Some(PAIRED));
    let diff: Vec<String> = (0..80).map(|number| format!("+line {number}")).collect();
    remote.ask(&Question {
        title: "apply this edit?".into(),
        call: "edit src/main.rs".into(),
        preview: Some(diff.join("\n")),
        file_name: "edit.diff".into(),
        always: true,
    });
    let asked = fake.wait_for("sendMessage", 1);
    assert!(asked[0]["text"].as_str().unwrap().contains("50 more lines"));
    let documents = fake.wait_for("sendDocument", 1);
    let form = documents[0]["multipart"].as_str().unwrap();
    assert!(form.contains("filename=\"edit.diff\"") && form.contains("+line 79"));
}

#[test]
fn a_prompt_sent_during_a_turn_is_marked_as_queued() {
    let fake = FakeTelegram::default();
    let (mut remote, _incoming) = start(&fake, Some(PAIRED));
    remote.prompt_received("next task", PROMPT_MESSAGE, true);
    wait_until(|| reactions(&fake) == ["🫡"]);
    remote.turn_started("next task");
    wait_until(|| reactions(&fake) == ["🫡", "👀"]);
}
