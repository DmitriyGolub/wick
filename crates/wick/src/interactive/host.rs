//! The agent runs a turn on its own thread and talks to the interface through one channel.

use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use wick_agent::bus::{AgentEvent, Answer};
use wick_agent::permissions::Mode;
use wick_agent::{Agent, Compaction, Host, ToolReply, ToolRunner, TurnEnd};
use wick_plugins::mcp::{PREFIX, Servers};
use wick_tools::ToolContext;
use wick_wire::WireError;

use wick_tools::Checkpoints;

/// Everything the interface reacts to: keys, agent events, questions, the end of a turn.
pub enum Message {
    Input(crossterm::event::Event),
    Agent(AgentEvent),
    ToolDone(ToolResult),
    Update(String),
    /// SIGTERM or SIGHUP arrived: leave as on quit, with the signal's exit status.
    Signal(i32),
    Model(wick_wire::ModelFacts),
    /// The `/model` list, gathered in the background.
    Models(super::models::Found),
    Price(Option<crate::pricing::Price>),
    /// The lines the user's `/statusline` command printed.
    StatusLine(Option<Vec<String>>),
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
    /// `/login local` found a server.
    LocalServer(Box<wick_agent::ModelTarget>),
    /// Work a command did on another thread, finished here on the interface's.
    Background(Background),
}

/// What a command's background thread hands back to the interface.
pub type Background = Box<dyn FnOnce(&mut super::Interface) + Send>;

/// Runs `work` on a new thread and `then` with its result on the interface's thread.
pub fn in_background<Output: Send + 'static>(
    sender: &Sender<Message>,
    work: impl FnOnce() -> Output + Send + 'static,
    then: impl FnOnce(&mut super::Interface, Output) + Send + 'static,
) {
    let sender = sender.clone();
    std::thread::spawn(move || {
        let output = work();
        let finish: Background = Box::new(move |interface| then(interface, output));
        let _ = sender.send(Message::Background(finish));
    });
}

/// A tool call that finished, to show in the scrollback.
pub struct ToolResult {
    /// What the call was about, when the running tool line does not say it.
    pub summary: Option<String>,
    pub name: String,
    pub output: String,
    pub is_error: bool,
    /// The diff an edit or a write made.
    pub change: Option<super::preview::Body>,
    /// The user ran it with `!`: its output shows at once, never folded into exploring.
    pub by_user: bool,
}

impl ToolResult {
    fn of(name: &str, summary: Option<&str>, reply: &ToolReply) -> Self {
        Self {
            summary: summary.map(str::to_owned),
            name: name.to_owned(),
            output: reply.text.clone(),
            is_error: reply.is_error,
            change: None,
            by_user: false,
        }
    }
}

/// A mode the interface picked while the turn had the session, shared with the turn's host.
pub type RequestedMode = Arc<Mutex<Option<Mode>>>;

/// The agent and the file stamps it relies on travel together between threads.
pub struct Session {
    pub agent: Agent,
    pub tools: Arc<ToolContext>,
    pub checkpoints: Checkpoints,
    pub servers: Servers,
    pub requested_mode: RequestedMode,
    /// What the last `/undo` took, for `/redo`; gone once the conversation goes on.
    pub redo: Option<super::undo::Redo>,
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
            requested_mode: RequestedMode::default(),
            redo: None,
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
        self.redo = None;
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
    requested_mode: &'session RequestedMode,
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
        let closed = Answer::No {
            reason: "the interface closed".into(),
        };
        let call = (tool, arguments, summary);
        let answer = ask_approval(&self.sender, self.tools, call).unwrap_or(closed);
        if answer == Answer::AlwaysInProject {
            self.save_grant(tool, arguments);
        }
        answer
    }

    fn describe_call(&mut self, name: &str, arguments: &Value) -> Option<Value> {
        crate::browser::describe(name, arguments, self.tools)
    }

    fn requested_mode(&mut self) -> Option<Mode> {
        self.requested_mode.lock().ok()?.take()
    }

    fn run_tool(&mut self, name: &str, arguments: &Value) -> ToolReply {
        let tools = self.tools;
        self.run_with(name, arguments, tools)
    }

    fn run_tool_stopped_by(
        &mut self,
        name: &str,
        arguments: &Value,
        stop: &Arc<AtomicBool>,
    ) -> ToolReply {
        self.run_with(name, arguments, &self.tools.stopped_by(stop))
    }

    fn reader(&self) -> Option<Arc<dyn ToolRunner>> {
        Some(crate::reader::Reader::shared(self.tools, self.servers))
    }

    fn show_result(&mut self, name: &str, summary: &str, reply: &ToolReply) {
        let result = ToolResult::of(name, Some(summary), reply);
        let _ = self.sender.send(Message::ToolDone(result));
    }

    fn subagent_done(&mut self, summary: &str, reply: &ToolReply) {
        let result = ToolResult::of(wick_agent::turn::subagent::NAME, Some(summary), reply);
        let _ = self.sender.send(Message::ToolDone(result));
    }
}

impl ChannelHost<'_> {
    /// Runs a tool with `tools`, keeping a checkpoint before it changes files.
    fn run_with(&mut self, name: &str, arguments: &Value, tools: &ToolContext) -> ToolReply {
        let is_mcp = name.starts_with(PREFIX);
        if CHANGING_TOOLS.contains(&name) || is_mcp {
            self.checkpoints.before_change();
        }
        let change = matches!(name, "edit" | "write")
            .then(|| super::preview::change(name, arguments, tools))
            .flatten();
        let reply = crate::reader::run_tool(name, arguments, tools, self.servers);
        let _ = self.sender.send(Message::ToolDone(ToolResult {
            change: change.filter(|_| !reply.is_error),
            ..ToolResult::of(name, None, &reply)
        }));
        reply
    }

    /// "Always in this project": the rule goes to the user config, and a line says where.
    fn save_grant(&self, tool: &str, arguments: &Value) {
        let root = &self.tools.root;
        let file = crate::paths::Paths::detect().config_file();
        let project = crate::trust::project_folder(root);
        for rule in wick_agent::permissions::always_rules(tool, arguments, root) {
            if let Err(error) = crate::config::grants::save(&file, &project, &rule) {
                let text = format!("{rule} holds for this session only: {error}");
                let _ = self.sender.send(Message::Agent(AgentEvent::Notice(text)));
            }
        }
    }
}

/// Runs one turn on a new thread and sends the session back when it ends.
pub fn start_turn(mut session: Box<Session>, prompt: wick_wire::Message, sender: Sender<Message>) {
    std::thread::spawn(move || {
        let session_ref = &mut *session;
        session_ref.redo = None;
        crate::media::offer_tools(&mut session_ref.agent, &session_ref.tools.media);
        crate::mcp::offer_tools(&mut session_ref.agent, &session_ref.servers);
        crate::browser::offer_tool(&mut session_ref.agent, &session_ref.tools);
        session_ref
            .checkpoints
            .begin_turn(session_ref.agent.history.len());
        let end = {
            let mut host = ChannelHost {
                sender: sender.clone(),
                tools: &session_ref.tools,
                checkpoints: &mut session_ref.checkpoints,
                servers: &session_ref.servers,
                requested_mode: &session_ref.requested_mode,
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
/// Asks the interface about a call and waits; `None` once the interface is gone.
pub fn ask_approval(
    sender: &Sender<Message>,
    tools: &ToolContext,
    (tool, arguments, summary): (&str, &Value, &str),
) -> Option<Answer> {
    let (reply, answer) = channel();
    let question = Message::Approve {
        tool: tool.to_owned(),
        summary: crate::render::with_media_note(tool, arguments, summary, tools),
        preview: super::preview::of(tool, arguments, tools),
        reply,
    };
    sender.send(question).ok()?;
    answer.recv().ok()
}

pub fn start_compact(mut session: Box<Session>, keep_tokens: u64, sender: Sender<Message>) {
    std::thread::spawn(move || {
        session.redo = None;
        let result = session.agent.compact(keep_tokens);
        if result.is_ok() {
            session.checkpoints.clear();
            session.save_checkpoints();
        }
        let _ = sender.send(Message::Compacted { session, result });
    });
}
