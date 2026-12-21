use std::fmt::Write as _;
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::{Value, json};
use wick_wire::fake_server::{Response, Seen, serve};
use wick_wire::{Client, ContentBlock, Endpoint, Usage};

use super::*;
use crate::hooks::HookState;
use crate::permissions::{Mode, Permissions};

/// A model server that answers each request with the next canned SSE body.
pub(super) fn fake_model(replies: Vec<String>) -> (String, JoinHandle<Vec<Value>>) {
    fake_http(replies.into_iter().map(Response::events).collect())
}

/// A server that answers each request with the next answer and hands back the request bodies.
pub(super) fn fake_http(answers: Vec<Response>) -> (String, JoinHandle<Vec<Value>>) {
    let (address, server) = serve(answers);
    let bodies = std::thread::spawn(move || {
        server
            .join()
            .unwrap_or_default()
            .iter()
            .map(Seen::json)
            .collect()
    });
    (address, bodies)
}

pub(super) fn sse(chunks: &[Value]) -> String {
    let mut body = String::new();
    for chunk in chunks {
        let _ = write!(
            body,
            "data: {chunk}

"
        );
    }
    body + "data: [DONE]

"
}

pub(super) struct RecordingHost {
    pub(super) approvals: Vec<String>,
    pub(super) answer: Answer,
}

impl Host for RecordingHost {
    fn event(&mut self, _event: AgentEvent) {}

    fn approve(&mut self, _tool: &str, _arguments: &Value, summary: &str) -> Answer {
        self.approvals.push(summary.into());
        self.answer.clone()
    }

    fn run_tool(&mut self, name: &str, arguments: &Value) -> ToolReply {
        ToolReply::text(format!("{name} ran with {arguments}"), false)
    }
}

pub(super) fn agent(address: String, mode: Mode) -> Agent {
    Agent {
        client: Client::new(),
        target: ModelTarget {
            endpoint: Endpoint {
                provider: "test".into(),
                base_url: address,
                api_key: None,
                idle_timeout: Duration::from_secs(5),
            },
            model: "test-model".into(),
            max_tokens: None,
            cache_breakpoints: false,
            effort: None,
            reasoning_field: wick_wire::ReasoningField::default(),
        },
        system: "system".into(),
        tools: vec![],
        permissions: Permissions::new(mode, &[], &[], &[]),
        root: PathBuf::from("/work"),
        blobs: PathBuf::from("/work/blobs"),
        sees_images: true,
        subagent: false,
        cache: crate::cache::CacheDoctor::default(),
        budget: crate::ContextBudget::default(),
        loops: crate::LoopLimits::default(),
        history: vec![],
        session: None,
        cancel: Arc::new(AtomicBool::new(false)),
        usage: Usage::default(),
        hooks: HookState::default(),
    }
}

pub(super) fn tool_call_reply(name: &str, arguments: &str) -> String {
    sse(&[
        json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "id": "c1", "function": {"name": name, "arguments": arguments}}]}}]}),
        json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}], "usage": {"prompt_tokens": 50, "completion_tokens": 5}}),
    ])
}

pub(super) fn text_reply(text: &str) -> String {
    sse(&[json!({"choices": [{"delta": {"content": text}, "finish_reason": "stop"}]})])
}

#[test]
fn runs_a_tool_then_answers() {
    let (address, server) = fake_model(vec![
        tool_call_reply("read", "{\"path\":\"a.rs\"}"),
        text_reply("All good."),
    ]);
    let mut agent = agent(address, Mode::Ask);
    let mut host = RecordingHost {
        approvals: vec![],
        answer: Answer::Yes,
    };
    let end = agent.run_turn("check a.rs", &mut host);
    assert_eq!(
        end,
        TurnEnd::Answered {
            text: "All good.".into()
        }
    );
    assert_eq!(host.approvals, Vec::<String>::new());
    assert_eq!(agent.usage.input, 50);
    let requests = server.join().unwrap();
    let second = requests[1]["messages"].as_array().unwrap();
    assert_eq!(second.last().unwrap()["role"], "tool");
    assert!(
        second.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("read ran with")
    );
}

#[test]
fn declined_command_goes_back_to_the_model_with_the_reason() {
    let (address, server) = fake_model(vec![
        tool_call_reply("bash", "{\"command\":\"rm -rf dist\"}"),
        text_reply("Ok, not deleting."),
    ]);
    let mut agent = agent(address, Mode::Ask);
    let mut host = RecordingHost {
        approvals: vec![],
        answer: Answer::No {
            reason: "keep dist".into(),
        },
    };
    agent.run_turn("clean up", &mut host);
    assert_eq!(host.approvals, ["rm -rf dist"]);
    let result = agent.history[2].content.first().cloned();
    let Some(ContentBlock::ToolResult {
        is_error, content, ..
    }) = result
    else {
        panic!("no tool result")
    };
    assert!(is_error);
    assert_eq!(
        content,
        [ContentBlock::Text {
            text: "the user declined this call: keep dist".into()
        }]
    );
    server.join().unwrap();
}

#[test]
fn a_reply_with_only_thinking_gets_a_nudge_instead_of_ending_the_turn() {
    let thinking_only = sse(&[
        json!({"choices": [{"delta": {"reasoning_content": "I should read calc.py."}}]}),
        json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}),
    ]);
    let (address, server) = fake_model(vec![thinking_only, text_reply("Fixed.")]);
    let mut agent = agent(address, Mode::Ask);
    let mut host = RecordingHost {
        approvals: vec![],
        answer: Answer::Yes,
    };
    let end = agent.run_turn("fix it", &mut host);
    assert_eq!(
        end,
        TurnEnd::Answered {
            text: "Fixed.".into()
        }
    );
    let requests = server.join().unwrap();
    let last = requests[1]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["role"], "user");
    assert!(
        last["content"]
            .as_str()
            .unwrap()
            .starts_with("[wick: your last reply")
    );
}

#[test]
fn a_rate_limit_is_retried_after_the_wait_the_server_asks_for() {
    let answer =
        sse(&[json!({"choices": [{"delta": {"content": "done"}, "finish_reason": "stop"}]})]);
    let (address, server) = fake_http(vec![
        Response::new(429, "text/plain", "busy").with_header("retry-after", "0"),
        Response::new(503, "text/plain", "").with_header("retry-after-ms", "10"),
        Response::events(answer),
    ]);
    let mut agent = agent(address, Mode::Ask);
    let mut host = RecordingHost {
        approvals: vec![],
        answer: Answer::Yes,
    };
    let started = std::time::Instant::now();
    assert_eq!(
        agent.run_turn("hi", &mut host),
        TurnEnd::Answered {
            text: "done".into()
        }
    );
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(server.join().unwrap().len(), 3);
}

#[test]
fn stopping_does_not_wait_for_a_silent_server() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let _connection = listener.accept();
        std::thread::sleep(Duration::from_secs(5));
    });
    let mut agent = agent(address, Mode::Ask);
    let cancel = Arc::clone(&agent.cancel);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    let mut host = RecordingHost {
        approvals: vec![],
        answer: Answer::Yes,
    };
    let started = std::time::Instant::now();
    assert_eq!(agent.run_turn("hi", &mut host), TurnEnd::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(1));
    assert_eq!(agent.history, Vec::<Message>::new());
}

#[test]
fn a_subagent_starts_from_the_parents_prompt_and_only_its_answer_comes_back() {
    let (address, server) = fake_model(vec![
        tool_call_reply("agent", "{\"task\":\"find where parsing happens\"}"),
        tool_call_reply("agent", "{\"task\":\"go deeper\"}"),
        text_reply("Parsing is in src/parse.rs:12."),
        text_reply("Done: src/parse.rs:12."),
    ]);
    let mut agent = agent(address, Mode::Plan);
    agent.tools = vec![super::subagent::spec()];
    let folder = std::env::temp_dir().join(format!("wick-subagent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    agent.session = Some(SessionLog::create(&folder, "parent", json!({})).unwrap());
    let mut host = RecordingHost {
        approvals: vec![],
        answer: Answer::Yes,
    };
    let end = agent.run_turn("explain parsing", &mut host);
    let child_log = std::fs::read_to_string(folder.join("parent").join("agent-1.jsonl")).unwrap();
    assert!(
        child_log.contains("find where parsing happens") && child_log.contains("src/parse.rs:12")
    );
    std::fs::remove_dir_all(&folder).unwrap();
    assert_eq!(
        end,
        TurnEnd::Answered {
            text: "Done: src/parse.rs:12.".into()
        }
    );
    let requests = server.join().unwrap();
    let parent = requests[0]["messages"].as_array().unwrap();
    let child = requests[1]["messages"].as_array().unwrap();
    assert_eq!(child[..parent.len()], parent[..]);
    assert_eq!(requests[1]["tools"], requests[0]["tools"]);
    assert!(
        child.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .ends_with("find where parsing happens")
    );
    let refused = requests[2]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert!(
        refused["content"]
            .as_str()
            .unwrap()
            .contains("cannot start another")
    );
    let back = requests[3]["messages"].as_array().unwrap();
    assert_eq!(back.len(), parent.len() + 2);
    assert_eq!(
        back.last().unwrap()["content"],
        "Parsing is in src/parse.rs:12."
    );
}

struct NoticeHost(Vec<String>);

impl Host for NoticeHost {
    fn event(&mut self, event: AgentEvent) {
        if let AgentEvent::CacheMiss(line) = event {
            self.0.push(line);
        }
    }

    fn approve(&mut self, _tool: &str, _arguments: &Value, _summary: &str) -> Answer {
        Answer::Yes
    }

    fn run_tool(&mut self, _name: &str, _arguments: &Value) -> ToolReply {
        ToolReply::text("", false)
    }
}

#[test]
fn a_tool_added_between_turns_is_named_as_the_cache_miss() {
    let (address, server) = fake_model(vec![text_reply("one"), text_reply("two")]);
    let mut agent = agent(address, Mode::Ask);
    let mut host = NoticeHost(Vec::new());
    agent.run_turn("first", &mut host);
    agent.tools.push(wick_wire::ToolSpec {
        name: "mcp__docs__find".into(),
        description: String::new(),
        parameters: json!({}),
    });
    agent.run_turn("second", &mut host);
    server.join().unwrap();
    assert_eq!(
        host.0,
        ["cache miss: tool list changed (added mcp__docs__find)"]
    );
}

#[test]
fn a_loaded_skill_allows_its_tools_for_the_rest_of_the_turn() {
    let (address, server) = fake_model(vec![
        tool_call_reply("skill", "{\"name\":\"release\"}"),
        tool_call_reply("bash", "{\"command\":\"git tag v1\"}"),
        text_reply("Tagged."),
        tool_call_reply("bash", "{\"command\":\"git tag v2\"}"),
        text_reply("Tagged again."),
    ]);
    let mut agent = agent(address, Mode::Ask);
    agent
        .permissions
        .set_skill_rules([("release".to_owned(), vec!["bash(git tag*)".to_owned()])]);
    let mut host = RecordingHost {
        approvals: vec![],
        answer: Answer::Yes,
    };
    agent.run_turn("release it", &mut host);
    assert_eq!(host.approvals, Vec::<String>::new());
    agent.run_turn("once more", &mut host);
    assert_eq!(host.approvals, ["git tag v2"]);
    server.join().unwrap();
}

mod context;
mod recovery;
mod side;
mod subagents;
