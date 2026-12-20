use serde_json::json;

use super::*;

fn host() -> RecordingHost {
    RecordingHost {
        approvals: vec![],
        answer: Answer::Yes,
    }
}

#[test]
fn an_error_inside_the_stream_fails_the_turn_without_a_nudge() {
    let failing = sse(&[
        json!({"choices": [{"delta": {"reasoning_content": "Let me"}}]}),
        json!({"error": {"message": "Error in iterating prediction stream: boom"}}),
    ]);
    let (address, server) = fake_model(vec![failing]);
    let mut agent = agent(address, Mode::Ask);
    let end = agent.run_turn("fix it", &mut host());
    let TurnEnd::Failed(WireError::Permanent { message, .. }) = end else {
        panic!("expected a failed turn, got {end:?}");
    };
    assert!(message.contains("Error in iterating prediction stream"));
    assert_eq!(server.join().unwrap().len(), 1);
    assert_eq!(agent.history, [Message::user_text("fix it")]);
}

#[test]
fn an_empty_reply_is_not_kept_in_the_history() {
    let empty = sse(&[json!({"choices": [{"delta": {}, "finish_reason": "stop"}]})]);
    let (address, server) = fake_model(vec![empty, text_reply("Fixed.")]);
    let mut agent = agent(address, Mode::Ask);
    agent.run_turn("fix it", &mut host());
    let requests = server.join().unwrap();
    let roles: Vec<&str> = requests[1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|message| message["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["system", "user", "user"]);
    assert!(
        agent
            .history
            .iter()
            .all(|message| !message.content.is_empty())
    );
}
