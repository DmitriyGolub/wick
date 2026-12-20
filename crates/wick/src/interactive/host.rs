//! The agent runs a turn on its own thread and talks to the interface through one channel.

use std::sync::mpsc::{Sender, channel};

use serde_json::Value;
use wick_agent::bus::{AgentEvent, Answer};
use wick_agent::{Agent, Host, ToolReply, TurnEnd};
use wick_tools::ToolContext;

/// Everything the interface reacts to: keys, agent events, questions, the end of a turn.
pub enum Message {
    Input(crossterm::event::Event),
    Agent(AgentEvent),
    ToolDone {
        name: String,
        output: String,
        is_error: bool,
    },
    Update(String),
    Approve {
        tool: String,
        summary: String,
        reply: Sender<Answer>,
    },
    TurnDone {
        session: Box<Session>,
        end: TurnEnd,
    },
}

/// The agent and the file stamps it relies on travel together between threads.
pub struct Session {
    pub agent: Agent,
    pub tools: ToolContext,
}

struct ChannelHost<'session> {
    sender: Sender<Message>,
    tools: &'session ToolContext,
}

impl Host for ChannelHost<'_> {
    fn event(&mut self, event: AgentEvent) {
        let _ = self.sender.send(Message::Agent(event));
    }

    fn approve(&mut self, tool: &str, _arguments: &Value, summary: &str) -> Answer {
        let (reply, answer) = channel();
        let question = Message::Approve {
            tool: tool.to_owned(),
            summary: summary.to_owned(),
            reply,
        };
        if self.sender.send(question).is_err() {
            return Answer::No {
                reason: "the interface closed".into(),
            };
        }
        answer.recv().unwrap_or(Answer::No {
            reason: "the interface closed".into(),
        })
    }

    fn run_tool(&mut self, name: &str, arguments: &Value) -> ToolReply {
        let output = wick_tools::run(name, arguments, self.tools);
        let _ = self.sender.send(Message::ToolDone {
            name: name.to_owned(),
            output: output.text.clone(),
            is_error: output.is_error,
        });
        ToolReply {
            text: output.text,
            is_error: output.is_error,
        }
    }
}

/// Runs one turn on a new thread and sends the session back when it ends.
pub fn start_turn(mut session: Box<Session>, prompt: String, sender: Sender<Message>) {
    std::thread::spawn(move || {
        let end = {
            let mut host = ChannelHost {
                sender: sender.clone(),
                tools: &session.tools,
            };
            session.agent.run_turn(&prompt, &mut host)
        };
        let _ = sender.send(Message::TurnDone { session, end });
    });
}
