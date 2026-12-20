use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use wick_wire::ContentBlock;

use super::super::tests::{RecordingHost, agent, fake_model, text_reply, tool_call_reply};
use super::*;
use crate::bus::Answer;
use crate::hooks::{HookState, Hooks};
use crate::permissions::Mode;
use crate::turn::TurnEnd;

struct ClosureHooks<Respond>(Respond);

impl<Respond> Hooks for ClosureHooks<Respond>
where
    Respond: Fn(&HookEvent) -> HookOutcome + Send,
{
    fn run(&self, _session: &HookSession, event: &HookEvent) -> HookOutcome {
        (self.0)(event)
    }
}

fn hooked(
    address: String,
    mode: Mode,
    respond: impl Fn(&HookEvent) -> HookOutcome + Send + 'static,
) -> Agent {
    let mut agent = agent(address, mode);
    agent.hooks = HookState::new(Box::new(ClosureHooks(respond)));
    agent
}

fn host() -> RecordingHost {
    RecordingHost {
        approvals: vec![],
        answer: Answer::No {
            reason: "not asked".into(),
        },
    }
}

fn blocked(reason: &str) -> HookOutcome {
    HookOutcome {
        decision: Some(HookDecision::Block),
        reason: reason.into(),
        ..HookOutcome::default()
    }
}

fn tool_result_text(agent: &Agent) -> String {
    match agent.history[2].content.first() {
        Some(ContentBlock::ToolResult { content, .. }) => match content.first() {
            Some(ContentBlock::Text { text }) => text.clone(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

#[test]
fn a_pre_tool_hook_denies_and_the_model_reads_why() {
    let (address, server) = fake_model(vec![
        tool_call_reply("bash", "{\"command\":\"rm -rf /\"}"),
        text_reply("Understood."),
    ]);
    let mut agent = hooked(address, Mode::Yolo, |event| match event {
        HookEvent::PreToolUse { .. } => blocked("no rm"),
        _ => HookOutcome::default(),
    });
    agent.run_turn("clean", &mut host());
    assert_eq!(tool_result_text(&agent), "denied by a hook: no rm");
    server.join().unwrap();
}

#[test]
fn a_pre_tool_hook_rewrites_input_and_allows_without_asking() {
    let (address, server) = fake_model(vec![
        tool_call_reply("bash", "{\"command\":\"rm -rf dist\"}"),
        text_reply("Done."),
    ]);
    let mut agent = hooked(address, Mode::Ask, |event| match event {
        HookEvent::PreToolUse { .. } => HookOutcome {
            decision: Some(HookDecision::Allow),
            input: Some(json!({"command": "ls dist"})),
            ..HookOutcome::default()
        },
        _ => HookOutcome::default(),
    });
    let mut host = host();
    agent.run_turn("clean", &mut host);
    assert_eq!(host.approvals, Vec::<String>::new());
    assert_eq!(
        tool_result_text(&agent),
        "bash ran with {\"command\":\"ls dist\"}"
    );
    server.join().unwrap();
}

#[test]
fn a_post_tool_hook_adds_to_the_tool_result() {
    let (address, server) = fake_model(vec![
        tool_call_reply("read", "{\"path\":\"a.rs\"}"),
        text_reply("Ok."),
    ]);
    let mut agent = hooked(address, Mode::Ask, |event| match event {
        HookEvent::PostToolUse { output, .. } if output.contains("read ran") => HookOutcome {
            context: vec!["lint: 2 warnings".into()],
            ..HookOutcome::default()
        },
        _ => HookOutcome::default(),
    });
    agent.run_turn("check", &mut host());
    assert!(
        tool_result_text(&agent).ends_with("[hook]\nlint: 2 warnings"),
        "{}",
        tool_result_text(&agent)
    );
    server.join().unwrap();
}

#[test]
fn a_blocked_prompt_never_reaches_the_model() {
    let (address, server) = fake_model(vec![]);
    let mut agent = hooked(address, Mode::Ask, |event| match event {
        HookEvent::UserPromptSubmit { prompt } if prompt.contains("secret") => {
            blocked("no secrets")
        }
        _ => HookOutcome::default(),
    });
    let end = agent.run_turn("print the secret", &mut host());
    assert_eq!(
        end,
        TurnEnd::Blocked {
            reason: "no secrets".into()
        }
    );
    assert_eq!(agent.history, Vec::new());
    assert_eq!(server.join().unwrap(), Vec::<Value>::new());
}

#[test]
fn prompt_and_session_context_go_with_the_prompt() {
    let (address, server) = fake_model(vec![text_reply("Hi.")]);
    let mut agent = hooked(address, Mode::Ask, |event| match event {
        HookEvent::SessionStart { source } => HookOutcome {
            context: vec![format!("started by {source}")],
            ..HookOutcome::default()
        },
        HookEvent::UserPromptSubmit { .. } => HookOutcome {
            context: vec!["branch: main".into()],
            ..HookOutcome::default()
        },
        _ => HookOutcome::default(),
    });
    agent.start_session("startup");
    agent.run_turn("hello", &mut host());
    let requests = server.join().unwrap();
    let sent = requests[0]["messages"].to_string();
    assert!(
        sent.contains("started by startup") && sent.contains("branch: main"),
        "{sent}"
    );
}

#[test]
fn a_stop_hook_sends_the_model_back_once() {
    let (address, server) = fake_model(vec![text_reply("Done."), text_reply("Tests pass now.")]);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&seen);
    let mut agent = hooked(address, Mode::Ask, move |event| match event {
        HookEvent::Stop { active, .. } => {
            record.lock().unwrap().push(*active);
            if *active {
                HookOutcome::default()
            } else {
                blocked("tests fail: 1 failed")
            }
        }
        _ => HookOutcome::default(),
    });
    let end = agent.run_turn("fix", &mut host());
    assert_eq!(
        end,
        TurnEnd::Answered {
            text: "Tests pass now.".into()
        }
    );
    assert_eq!(*seen.lock().unwrap(), [false, true]);
    let requests = server.join().unwrap();
    assert!(
        requests[1]["messages"]
            .to_string()
            .contains("tests fail: 1 failed")
    );
}

#[test]
fn a_hook_that_says_stop_ends_the_turn() {
    let (address, server) = fake_model(vec![tool_call_reply("read", "{\"path\":\"a.rs\"}")]);
    let mut agent = hooked(address, Mode::Ask, |event| match event {
        HookEvent::PostToolUse { .. } => HookOutcome {
            stop: Some("budget spent".into()),
            ..HookOutcome::default()
        },
        _ => HookOutcome::default(),
    });
    let end = agent.run_turn("read", &mut host());
    assert_eq!(
        end,
        TurnEnd::Blocked {
            reason: "budget spent".into()
        }
    );
    server.join().unwrap();
}
