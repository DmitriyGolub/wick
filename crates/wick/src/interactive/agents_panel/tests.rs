use std::time::{Duration, Instant};

use wick_agent::bus::{AgentEvent, Stopper};
use wick_wire::{ContentBlock, Message, Role, StreamEvent, Usage};

use super::intake::{apply, doing};
use super::rows::{Row, row_line, window};
use super::viewing::transcript;
use super::*;
use crate::interactive::screen::visible_width;
use crate::style::{Color, Painter};

fn entry(id: u64) -> Entry {
    Entry::new(
        Key::Subagent(id),
        format!("agent {id}"),
        Some(Stopper::default()),
        None,
    )
}

#[test]
fn a_call_reads_as_what_the_agent_does() {
    assert_eq!(doing("read", "src/main.rs"), "Reading src/main.rs");
    assert_eq!(doing("bash", "cargo test"), "Running cargo test");
    assert_eq!(doing("plan", ""), "plan");
}

#[test]
fn events_count_tokens_build_the_transcript_and_mark_a_waiting_approval() {
    let painter = Painter::plain();
    let mut entry = entry(1);
    let usage = Usage {
        input: 100,
        output: 7,
        ..Usage::default()
    };
    apply(
        &mut entry,
        &AgentEvent::Stream(StreamEvent::Usage(usage)),
        None,
        painter,
    );
    apply(
        &mut entry,
        &AgentEvent::Stream(StreamEvent::Usage(usage)),
        None,
        painter,
    );
    assert_eq!((entry.usage.input, entry.usage.output), (200, 14));
    let approval = AgentEvent::Approval {
        id: "c1".into(),
        tool: "bash".into(),
        summary: "ls".into(),
    };
    apply(&mut entry, &approval, None, painter);
    assert_eq!(entry.state, State::Waiting);
    let start = AgentEvent::ToolStart {
        id: "c1".into(),
        name: "bash".into(),
        summary: "ls".into(),
    };
    apply(&mut entry, &start, None, painter);
    assert_eq!(entry.state, State::Running);
    assert_eq!(entry.doing, "Running ls");
    let text = AgentEvent::Stream(StreamEvent::TextDelta("Found it.\nIn a".into()));
    apply(&mut entry, &text, None, painter);
    assert_eq!(entry.partial, "In a");
    assert!(entry.lines.last().unwrap().ends_with("Found it."));
}

#[test]
fn stopping_all_stops_only_the_agents_that_run_and_old_ones_leave() {
    let mut agents = Agents::default();
    let mut finished = entry(1);
    finished.state = State::Done;
    finished.ended = Instant::now().checked_sub(RECENT + Duration::from_secs(1));
    agents.entries = vec![finished, entry(2)];
    assert_eq!(agents.stop_all(), 1);
    let flags: Vec<bool> = agents
        .entries
        .iter()
        .map(|entry| entry.stop.as_ref().unwrap().is_stopped())
        .collect();
    assert_eq!(flags, [false, true]);
    agents.viewing = Some(Key::Subagent(1));
    agents.forget_old();
    assert_eq!(agents.entries.len(), 1);
    assert_eq!(agents.viewing, None);
}

#[test]
fn a_subagent_log_reads_as_its_task_calls_and_answer() {
    let messages = vec![
        Message {
            role: Role::User,
            content: vec![
                ContentBlock::Text {
                    text: "[wick: you are a subagent. Do the task]".into(),
                },
                ContentBlock::Text {
                    text: "find the parser".into(),
                },
            ],
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolCall {
                id: "c1".into(),
                name: "bash".into(),
                arguments: serde_json::json!({"command": "ls"}),
            }],
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                call_id: "c1".into(),
                content: vec![ContentBlock::Text {
                    text: "parse.rs\nexit 0".into(),
                }],
                is_error: false,
            }],
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Text {
                text: "It is in parse.rs.".into(),
            }],
        },
    ];
    let lines = transcript(
        Painter::plain(),
        &messages,
        std::path::Path::new("/work"),
        80,
    );
    assert_eq!(lines[0], "› find the parser");
    assert!(
        lines[1].contains("ls") && lines[1].contains("exit 0"),
        "{lines:?}"
    );
    assert_eq!(lines.last().unwrap(), "  It is in parse.rs.");
}

#[test]
fn a_row_fits_narrow_and_wide_terminals() {
    let row = Row {
        key: Some(Key::Subagent(1)),
        mark: "✓",
        color: Color::Leaf,
        name: "explore".into(),
        doing: "Reading crates/wick/src/interactive/commands.rs and README.md".into(),
        stats: "1m 12s · ↓ 57.1k ↑ 1.2k tokens".into(),
    };
    for width in [39, 79, 159] {
        let line = row_line(Painter::plain(), &row, true, 8, width);
        assert!(visible_width(&line) <= width, "{width}: {line}");
        assert!(line.starts_with("❯ ✓ explore"), "{line}");
    }
    let wide = row_line(Painter::plain(), &row, false, 8, 159);
    assert!(
        wide.contains("README.md") && wide.ends_with("tokens"),
        "{wide}"
    );
}

#[test]
fn the_window_keeps_the_selected_row_and_the_keys_within_the_room() {
    assert_eq!(window(3, 10, 0), (0, 3));
    assert_eq!(window(12, 20, 11), (5, 7));
    assert_eq!(window(5, 3, 4), (3, 2));
}
