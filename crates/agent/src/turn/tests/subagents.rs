use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use super::{agent, fake_model, text_reply, tool_call_reply};
use crate::bus::{AgentEvent, Answer, Stopper, SubagentEnding, SubagentNews};
use crate::permissions::Mode;
use crate::turn::{Host, ToolReply, TurnEnd};

/// Keeps what subagents report and stops one as soon as it calls a tool, when told to.
#[derive(Default)]
struct WatchingHost {
    started: Vec<(u64, String)>,
    events: usize,
    endings: Vec<SubagentEnding>,
    stop: Option<Stopper>,
    stop_at_tool: bool,
    stopped_tools: Vec<bool>,
}

impl Host for WatchingHost {
    fn event(&mut self, event: AgentEvent) {
        let AgentEvent::Subagent { id, news } = event else {
            return;
        };
        match news {
            SubagentNews::Started { name, stop, .. } => {
                self.started.push((id, name));
                self.stop = Some(stop);
            }
            SubagentNews::Event(inner) => {
                self.events += 1;
                if self.stop_at_tool
                    && matches!(*inner, AgentEvent::ToolStart { .. })
                    && let Some(stop) = &self.stop
                {
                    stop.stop();
                }
            }
            SubagentNews::Ended(ending) => self.endings.push(ending),
        }
    }

    fn approve(&mut self, _tool: &str, _arguments: &Value, _summary: &str) -> Answer {
        Answer::Yes
    }

    fn run_tool(&mut self, name: &str, _arguments: &Value) -> ToolReply {
        ToolReply::text(format!("{name} ran"), false)
    }

    fn run_tool_stopped_by(
        &mut self,
        name: &str,
        _arguments: &Value,
        stop: &Arc<AtomicBool>,
    ) -> ToolReply {
        if let Some(stopper) = &self.stop {
            stopper.stop();
        }
        self.stopped_tools.push(stop.load(Ordering::Relaxed));
        ToolReply::text(format!("{name} ran"), false)
    }
}

#[test]
fn a_subagent_reports_its_name_its_events_and_its_end_under_one_id() {
    let (address, _server) = fake_model(vec![
        tool_call_reply(
            "agent",
            "{\"task\":\"read the parser\",\"name\":\"parser\"}",
        ),
        text_reply("It parses."),
        text_reply("Done."),
    ]);
    let mut agent = agent(address, Mode::Plan);
    agent.tools = vec![super::super::subagent::spec()];
    let mut host = WatchingHost::default();
    agent.run_turn("explain", &mut host);
    assert_eq!(host.started.len(), 1);
    assert_eq!(host.started[0].1, "parser");
    assert!(host.events >= 2);
    assert_eq!(host.endings, [SubagentEnding::Answered]);
}

#[test]
fn stopping_one_subagent_leaves_the_parent_running() {
    let (address, server) = fake_model(vec![
        tool_call_reply("agent", "{\"task\":\"look around\"}"),
        tool_call_reply("read", "{\"path\":\"a.txt\"}"),
        text_reply("Carried on."),
    ]);
    let mut agent = agent(address, Mode::Yolo);
    agent.tools = vec![super::super::subagent::spec()];
    let mut host = WatchingHost {
        stop_at_tool: true,
        ..WatchingHost::default()
    };
    let end = agent.run_turn("explain", &mut host);
    assert_eq!(
        end,
        TurnEnd::Answered {
            text: "Carried on.".into()
        }
    );
    assert_eq!(host.endings, [SubagentEnding::Stopped]);
    let requests = server.join().unwrap();
    let last = requests[2]["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert!(
        last["content"]
            .as_str()
            .unwrap()
            .contains("stopped by the user")
    );
}

#[test]
fn a_subagent_without_a_name_is_named_by_its_first_words() {
    let name = super::super::subagent::short_name;
    assert_eq!(
        name(None, "find where the parser lives now"),
        "find where the parser"
    );
    assert_eq!(name(Some("  "), "one"), "one");
    assert_eq!(name(Some("explore"), "anything"), "explore");
    assert!(name(Some(&"x".repeat(50)), "").ends_with('…'));
}

#[test]
fn a_tool_of_a_subagent_runs_under_the_subagents_own_stop_flag() {
    let (address, _server) = fake_model(vec![
        tool_call_reply("agent", "{\"task\":\"look around\"}"),
        tool_call_reply("bash", "{\"command\":\"sleep 60\"}"),
        text_reply("Carried on."),
    ]);
    let mut agent = agent(address, Mode::Yolo);
    agent.tools = vec![super::super::subagent::spec()];
    let mut host = WatchingHost::default();
    agent.run_turn("explain", &mut host);
    assert_eq!(host.stopped_tools, [true]);
    assert_eq!(host.endings, [SubagentEnding::Stopped]);
}
