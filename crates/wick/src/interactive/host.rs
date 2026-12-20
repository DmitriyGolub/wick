//! The agent runs a turn on its own thread and talks to the interface through one channel.

use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use serde_json::Value;
use wick_agent::bus::{AgentEvent, Answer};
use wick_agent::{Agent, Compaction, Host, ToolReply, ToolRunner, TurnEnd};
use wick_plugins::mcp::{PREFIX, Servers};
use wick_tools::ToolContext;
use wick_wire::WireError;

use wick_tools::Checkpoints;

/// Everything the interface reacts to: keys, agent events, questions, the end of a turn.
pub enum Message {
    Input(crossterm::event::Event),
    Agent(AgentEvent),
    ToolDone {
        /// What the call was about, when the running tool line does not say it.
        summary: Option<String>,
        name: String,
        output: String,
        is_error: bool,
        /// The diff an edit or a write made.
        change: Option<super::preview::Body>,
    },
    Update(String),
    /// SIGTERM or SIGHUP arrived: leave as on quit, with the signal's exit status.
    Signal(i32),
    Model(wick_wire::ModelFacts),
    /// The `/model` list, gathered in the background.
    Models {
        lines: Vec<String>,
        choices: Vec<String>,
    },
    Price(Option<crate::pricing::Price>),
    Approve {
        tool: String,
        summary: String,
        preview: super::preview::Preview,
        reply: Sender<Answer>,
    },
    TurnDone {
        session: Box<Session>,
        end: TurnEnd,
    },
    /// A `!command` the user ran finished; the session comes back with it.
    ShellDone {
        session: Box<Session>,
        command: String,
        output: String,
        is_error: bool,
    },
    Compacted {
        session: Box<Session>,
        result: Result<Compaction, WireError>,
    },
    Remote(crate::remote::Incoming),
}

/// The agent and the file stamps it relies on travel together between threads.
pub struct Session {
    pub agent: Agent,
    pub tools: Arc<ToolContext>,
    pub checkpoints: Checkpoints,
    pub servers: Servers,
}

impl Session {
    pub fn start(
        agent: Agent,
        tools: Arc<ToolContext>,
        servers: wick_plugins::mcp::Servers,
    ) -> Box<Self> {
        let mut session = Box::new(Self {
            checkpoints: wick_tools::Checkpoints::new(
                crate::paths::Paths::detect().snapshots(&agent.root),
                agent.root.clone(),
            ),
            agent,
            tools,
            servers,
        });
        session.load_checkpoints();
        session
    }

    /// The file next to the session file that keeps the turns `/undo` can take back.
    fn checkpoints_file(&self) -> Option<std::path::PathBuf> {
        let log = self.agent.session.as_ref()?;
        Some(log.path.with_extension("undo.json"))
    }

    /// Keeps the turns `/undo` can take back with the session, for `wick -c` and `/resume`.
    pub fn save_checkpoints(&self) {
        let saved = self
            .agent
            .session
            .as_ref()
            .is_some_and(wick_agent::session::SessionLog::is_saved);
        if let Some(path) = self.checkpoints_file().filter(|_| saved) {
            let _ = std::fs::write(path, self.checkpoints.to_json().to_string());
        }
    }

    /// Takes back the turns saved with a resumed session; none for a new one.
    pub fn load_checkpoints(&mut self) {
        self.checkpoints.clear();
        let saved = self
            .checkpoints_file()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        if let Some(saved) = saved {
            let messages = self.agent.history.len();
            self.checkpoints.restore(&saved, messages);
        }
    }
}

struct ChannelHost<'session> {
    sender: Sender<Message>,
    tools: &'session Arc<ToolContext>,
    checkpoints: &'session mut Checkpoints,
    servers: &'session Servers,
}

const CHANGING_TOOLS: [&str; 5] = [
    "edit",
    "write",
    "bash",
    wick_tools::IMAGE_TOOL,
    wick_tools::VIDEO_TOOL,
];

impl Host for ChannelHost<'_> {
    fn event(&mut self, event: AgentEvent) {
        let _ = self.sender.send(Message::Agent(event));
    }

    fn approve(&mut self, tool: &str, arguments: &Value, summary: &str) -> Answer {
        let (reply, answer) = channel();
        let question = Message::Approve {
            tool: tool.to_owned(),
            summary: crate::render::with_media_note(tool, arguments, summary, self.tools),
            preview: super::preview::of(tool, arguments, self.tools),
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
        let is_mcp = name.starts_with(PREFIX);
        if CHANGING_TOOLS.contains(&name) || is_mcp {
            self.checkpoints.before_change();
        }
        let change = matches!(name, "edit" | "write")
            .then(|| super::preview::change(name, arguments, self.tools))
            .flatten();
        let reply = if is_mcp {
            self.servers.call(name, arguments, self.tools)
        } else {
            let output = wick_tools::run(name, arguments, self.tools);
            ToolReply {
                text: output.text,
                is_error: output.is_error,
                images: output.images,
            }
        };
        let _ = self.sender.send(Message::ToolDone {
            summary: None,
            name: name.to_owned(),
            output: reply.text.clone(),
            is_error: reply.is_error,
            change: change.filter(|_| !reply.is_error),
        });
        reply
    }

    fn reader(&self) -> Option<Arc<dyn ToolRunner>> {
        Some(crate::reader::Reader::shared(self.tools, self.servers))
    }

    fn show_result(&mut self, name: &str, summary: &str, reply: &ToolReply) {
        let _ = self.sender.send(Message::ToolDone {
            summary: Some(summary.to_owned()),
            name: name.to_owned(),
            output: reply.text.clone(),
            is_error: reply.is_error,
            change: None,
        });
    }

    fn subagent_done(&mut self, summary: &str, reply: &ToolReply) {
        let _ = self.sender.send(Message::ToolDone {
            summary: Some(summary.to_owned()),
            name: wick_agent::turn::subagent::NAME.to_owned(),
            output: reply.text.clone(),
            is_error: reply.is_error,
            change: None,
        });
    }
}

/// Runs one turn on a new thread and sends the session back when it ends.
pub fn start_turn(mut session: Box<Session>, prompt: wick_wire::Message, sender: Sender<Message>) {
    std::thread::spawn(move || {
        let session_ref = &mut *session;
        crate::media::offer_tools(&mut session_ref.agent, &session_ref.tools.media);
        crate::mcp::offer_tools(&mut session_ref.agent, &session_ref.servers);
        session_ref
            .checkpoints
            .begin_turn(session_ref.agent.history.len());
        let end = {
            let mut host = ChannelHost {
                sender: sender.clone(),
                tools: &session_ref.tools,
                checkpoints: &mut session_ref.checkpoints,
                servers: &session_ref.servers,
            };
            session_ref.agent.run_turn_with(prompt, &mut host)
        };
        let _ = sender.send(Message::TurnDone { session, end });
    });
}

/// Runs a command the user typed after `!` on a new thread, with the tools' sandbox and limits.
pub fn start_shell(session: Box<Session>, command: String, sender: Sender<Message>) {
    std::thread::spawn(move || {
        let arguments = serde_json::json!({ "command": command });
        let output = wick_tools::run("bash", &arguments, &session.tools);
        let _ = sender.send(Message::ShellDone {
            session,
            command,
            output: output.text,
            is_error: output.is_error,
        });
    });
}

/// Asks the model for a summary on a new thread and sends the session back.
pub fn start_compact(mut session: Box<Session>, keep_tokens: u64, sender: Sender<Message>) {
    std::thread::spawn(move || {
        let result = session.agent.compact(keep_tokens);
        if result.is_ok() {
            session.checkpoints.clear();
            session.save_checkpoints();
        }
        let _ = sender.send(Message::Compacted { session, result });
    });
}
