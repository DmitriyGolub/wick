use serde_json::json;

use super::*;

fn said(text: &str) -> Message {
    Message {
        role: wick_wire::Role::Assistant,
        content: vec![ContentBlock::Text { text: text.into() }],
    }
}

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

/// Answers every tool call with a long output.
struct VerboseHost {
    notices: Vec<String>,
}

impl Host for VerboseHost {
    fn event(&mut self, event: AgentEvent) {
        if let AgentEvent::Notice(notice) = event {
            self.notices.push(notice);
        }
    }

    fn approve(&mut self, _tool: &str, _arguments: &Value, _summary: &str) -> Answer {
        Answer::Yes
    }

    fn run_tool(&mut self, _name: &str, _arguments: &Value) -> ToolReply {
        ToolReply::text("line of output\n".repeat(400), false)
    }
}

#[test]
fn a_turn_that_outgrows_the_window_clears_outputs_before_the_next_request() {
    let (address, server) = fake_model(vec![
        tool_call_reply("read", "{\"path\":\"a.rs\"}"),
        text_reply("Read it."),
    ]);
    let mut agent = agent(address, Mode::Yolo);
    agent.budget = ContextBudget::new(Some(2_000), None);
    let mut host = VerboseHost { notices: vec![] };
    agent.run_turn("read a.rs", &mut host);
    let requests = server.join().unwrap();
    let result = &requests[1]["messages"][3];
    assert_eq!(result["role"], "tool");
    assert!(
        result["content"]
            .as_str()
            .unwrap()
            .starts_with("[output cleared to save context: read a.rs")
    );
    assert_eq!(host.notices.len(), 1);
}

#[test]
fn a_context_overflow_folds_older_turns_and_sends_again() {
    let refusal = r#"{"error":{"message":"This model's maximum context length is 8192 tokens","code":"context_length_exceeded"}}"#;
    let answer = text_reply("Done.");
    let (address, server) = fake_http(vec![
        Response::new(400, "application/json", refusal),
        Response::events(answer),
    ]);
    let mut agent = agent(address, Mode::Ask);
    agent.history = vec![
        Message::user_text("first"),
        said(&"a long answer ".repeat(400)),
        Message::user_text("second"),
        said("two"),
    ];
    let end = agent.run_turn("third", &mut host());
    assert_eq!(
        end,
        TurnEnd::Answered {
            text: "Done.".into()
        }
    );
    let requests = server.join().unwrap();
    let first = requests[1]["messages"][1]["content"].as_str().unwrap();
    assert!(first.starts_with(crate::turn::fold::FOLD_HEADER));
    assert_eq!(
        requests[1]["messages"].as_array().unwrap().last().unwrap()["content"],
        "third"
    );
}

#[test]
fn a_call_repeated_with_the_same_result_is_named_then_ends_the_turn() {
    let call = tool_call_reply("bash", r#"{"command":"npm run build"}"#);
    let (address, server) = fake_model(vec![call.clone(), call.clone(), call.clone(), call]);
    let mut agent = agent(address, Mode::Yolo);
    let end = agent.run_turn("make the build pass", &mut host());
    let TurnEnd::Looping { reason } = end else {
        panic!("the turn did not stop: {end:?}");
    };
    assert!(reason.contains("`bash` call"), "{reason}");
    let requests = server.join().unwrap();
    assert_eq!(requests.len(), 4);
    let warned = requests[3]["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(warned.contains("[wick: the same `bash` call"), "{warned}");
}

#[test]
fn a_reply_stuck_on_one_line_is_cut_and_the_model_told() {
    let line = "I will now check the build output once more.\n";
    let (address, server) = fake_model(vec![text_reply(&line.repeat(40)), text_reply("Done.")]);
    let mut agent = agent(address, Mode::Yolo);
    let end = agent.run_turn("fix it", &mut host());
    assert_eq!(
        end,
        TurnEnd::Answered {
            text: "Done.".into()
        }
    );
    let requests = server.join().unwrap();
    let last = requests[1]["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(last.contains("said the line \"I will now check"), "{last}");
}
