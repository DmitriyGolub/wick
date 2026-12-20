//! `wick` with no prompt: a conversation in the terminal with the input pinned at the bottom.

mod assist;
mod clipboard;
mod commands;
mod completion;
mod diff;
mod editor;
mod external;
mod host;
mod keys;
mod mode;
mod models;
mod preview;
mod remote;
mod replay;
mod screen;
mod settings;
mod share;
mod skills;
mod status;
mod terminal;
mod transcript;
mod turns;
mod view;

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use wick_agent::Agent;
use wick_agent::bus::Answer;
use wick_tools::Skills;
use wick_wire::Usage;

use crate::cli::Options;
use crate::style::{Color, Painter};
use editor::Editor;
use host::{Message, Session};
use screen::Screen;

const TICK: Duration = Duration::from_millis(100);
const KEY_POLL: Duration = Duration::from_millis(50);

/// A question from the agent that waits for a key.
struct Approval {
    reply: Sender<Answer>,
    tool: String,
    summary: String,
    preview: preview::Preview,
    asking_reason: bool,
}

/// What the last lines in the scrollback were, to space the next ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    Prompt,
    Answer,
    Work,
}

/// Modes to go back to: the one before `/plan`, and the one before a `/review` turn.
#[derive(Default)]
struct Modes {
    before_plan: String,
    after_review: Option<wick_agent::permissions::Mode>,
}

/// The thought the model is having now: when it began and its last words.
struct Thinking {
    started: Instant,
    tail: String,
}

/// What is on screen and what the user is doing right now.
struct Interface {
    screen: Screen,
    painter: Painter,
    editor: Editor,
    session: Option<Box<Session>>,
    cancel: Arc<AtomicBool>,
    sender: Sender<Message>,
    skills: Arc<Skills>,
    model: String,
    mode: String,
    modes: Modes,
    finished: Vec<String>,
    partial: String,
    in_answer: bool,
    held_blanks: usize,
    markdown: crate::markdown::Markdown,
    previous: Option<Block>,
    thinking: Option<Thinking>,
    turn_started: Option<Instant>,
    turns: usize,
    turn_tokens: u64,
    streamed_characters: usize,
    running_tool: Option<(String, String)>,
    approval: Option<Approval>,
    usage: Usage,
    spend: crate::pricing::Spend,
    price: Option<crate::pricing::Price>,
    context: u64,
    update: Option<String>,
    opened: Instant,
    confirm: Option<commands::Confirm>,
    model_choices: Vec<String>,
    compacting: bool,
    queued: Vec<String>,
    completion_index: usize,
    completion_closed_at: Option<String>,
    images: Vec<wick_wire::BlobRef>,
    history_before_turn: usize,
    last_prompt: String,
    window: Option<u64>,
    sees_images: Option<bool>,
    compact_at: Option<f64>,
    keys_paused: Arc<AtomicBool>,
    requests: wick_wire::RequestGate,
    mcp: crate::mcp::Mcp,
    /// The media backends and what a running generation is doing, shared with the turn thread.
    media: crate::run::MediaSlot,
    progress: Arc<std::sync::Mutex<String>>,
    /// Commands the model started in the background; they stop when wick leaves.
    jobs: Arc<wick_tools::Jobs>,
    remote: Option<crate::remote::Remote>,
    quit: bool,
    pending: Option<keys::Pending>,
    mention_files: Vec<String>,
    title: &'static str,
    shell_notes: Vec<String>,
    exit_status: u8,
    hints: Hints,
}

/// What the interface remembers to explain the next question or the input.
#[derive(Debug, Default)]
struct Hints {
    /// Why the sandbox stopped the last command, for the question to run it without.
    sandbox_reason: Option<String>,
    /// `/undo` put the prompt back in the input; a line says so until the input is emptied.
    undone_prompt: bool,
    /// An `agent` call runs: its line is shown and the calls it makes go under it.
    subagent: bool,
    /// The model answered in plan mode: Enter on an empty input carries the plan out.
    plan_offer: bool,
}

pub fn run(options: &Options) -> ExitCode {
    let (agent, skills, mcp, media) = match crate::run::prepare(options, true) {
        Ok(prepared) => prepared,
        Err(message) => {
            eprintln!("wick: {message}");
            return ExitCode::from(2);
        }
    };
    crate::welcome::show(true, options.model.as_deref());
    let (sender, receiver) = channel();
    let mut interface = Interface::new(agent, skills, mcp, media, sender.clone());
    if !terminal::enter() {
        eprintln!("wick: this terminal does not support the interface; use wick -p");
        return ExitCode::from(2);
    }
    restore_terminal_on_panic();
    let signalled = sender.clone();
    terminal::watch_signals(move |signal| {
        let _ = signalled.send(Message::Signal(signal));
    });
    let news = sender.clone();
    crate::update::check_in_background(move |text| {
        let _ = news.send(Message::Update(text));
    });
    read_keys(sender, Arc::clone(&interface.keys_paused));
    models::detect_window(&mut interface);
    if interface
        .session
        .as_ref()
        .is_some_and(|session| !session.agent.history.is_empty())
    {
        interface.replay();
    } else if options.resume == Some(crate::cli::Resume::Choose(None)) {
        commands::list_sessions(&mut interface);
    }
    if options.remote {
        remote::start(&mut interface);
    }
    if let Some(prompt) = &options.opening {
        interface.start(prompt);
    }
    interface.redraw();
    interface.event_loop(&receiver);
    remote::close(&mut interface);
    interface.screen.close();
    terminal::leave();
    interface.mcp.servers.shutdown();
    interface.jobs.kill_all();
    interface.goodbye();
    ExitCode::from(interface.exit_status)
}

fn restore_terminal_on_panic() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        terminal::leave();
        previous(info);
    }));
}

/// Reads keys on its own thread; while `paused` is set it leaves the terminal to another program.
fn read_keys(sender: Sender<Message>, paused: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        loop {
            if paused.load(Ordering::Relaxed) {
                std::thread::sleep(KEY_POLL);
                continue;
            }
            match crossterm::event::poll(KEY_POLL) {
                Ok(false) => continue,
                Ok(true) => {}
                Err(_) => break,
            }
            let Ok(event) = crossterm::event::read() else {
                break;
            };
            if sender.send(Message::Input(event)).is_err() {
                break;
            }
        }
    });
}

fn tool_context(
    agent: &Agent,
    media: &crate::run::MediaSlot,
    skills: &Arc<Skills>,
) -> Arc<wick_tools::ToolContext> {
    Arc::new(crate::run::tool_context(agent, Arc::clone(media)).with_skills(Arc::clone(skills)))
}

impl Interface {
    fn new(
        agent: Agent,
        skills: Arc<Skills>,
        mcp: crate::mcp::Mcp,
        media: crate::run::MediaSlot,
        sender: Sender<Message>,
    ) -> Self {
        let tools = tool_context(&agent, &media, &skills);
        let requests = agent.client.gate().clone();
        Self {
            screen: Screen::new(),
            painter: Painter::for_stdout(),
            editor: Editor::with_history(crate::paths::Paths::detect().input_history(&agent.root)),
            cancel: Arc::clone(&agent.cancel),
            model: agent.target.model.clone(),
            mode: agent.permissions.mode.name().into(),
            modes: Modes::default(),
            progress: Arc::clone(&tools.progress),
            jobs: Arc::clone(&tools.jobs),
            session: Some(Session::start(agent, tools, mcp.servers.clone())),
            sender,
            skills,
            finished: Vec::new(),
            partial: String::new(),
            in_answer: false,
            held_blanks: 0,
            markdown: crate::markdown::Markdown::default(),
            previous: None,
            thinking: None,
            turn_started: None,
            turns: 0,
            turn_tokens: 0,
            streamed_characters: 0,
            running_tool: None,
            approval: None,
            usage: Usage::default(),
            spend: crate::pricing::Spend::default(),
            price: None,
            context: 0,
            update: None,
            opened: Instant::now(),
            confirm: None,
            model_choices: Vec::new(),
            compacting: false,
            queued: Vec::new(),
            completion_index: 0,
            completion_closed_at: None,
            images: Vec::new(),
            history_before_turn: 0,
            last_prompt: String::new(),
            window: None,
            sees_images: None,
            compact_at: None,
            keys_paused: Arc::new(AtomicBool::new(false)),
            requests,
            mcp,
            media,
            remote: None,
            quit: false,
            pending: None,
            mention_files: Vec::new(),
            title: "",
            shell_notes: Vec::new(),
            exit_status: 0,
            hints: Hints::default(),
        }
    }

    fn event_loop(&mut self, receiver: &Receiver<Message>) {
        while !self.quit {
            match receiver.recv_timeout(TICK) {
                Ok(message) => self.handle(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            while let Ok(message) = receiver.try_recv() {
                self.handle(message);
            }
            self.send_queued();
            self.redraw();
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Input(event) => keys::handle(self, &event),
            Message::Agent(event) => self.agent_event(event),
            Message::ToolDone {
                summary,
                name,
                output,
                is_error,
                change,
            } => self.tool_done(summary, &name, &output, is_error, change.as_ref()),
            Message::Update(text) => self.update = Some(text),
            Message::Models(found) => models::answered(self, found),
            Message::Signal(signal) => {
                self.cancel.store(true, Ordering::Relaxed);
                self.exit_status = u8::try_from(128 + signal).unwrap_or(1);
                self.quit = true;
            }
            Message::Model(facts) => {
                self.window = facts.window.or(self.window);
                self.sees_images = facts.sees_images;
            }
            Message::Price(price) => self.price = price,
            Message::Approve {
                tool,
                summary,
                preview,
                reply,
            } => {
                self.end_answer();
                self.tell_phone(|remote| remote.ask(&tool, &summary));
                terminal::notify(&format!("wick: {tool} is waiting for approval"));
                self.approval = Some(Approval {
                    reply,
                    tool,
                    summary,
                    preview,
                    asking_reason: false,
                });
            }
            Message::TurnDone { session, end } => self.turn_done(session, &end),
            Message::ShellDone {
                session,
                command,
                output,
                is_error,
            } => self.shell_done(session, &command, &output, is_error),
            Message::Compacted { session, result } => self.compacted(session, result),
            Message::Remote(incoming) => remote::handle(self, incoming),
        }
    }

    fn redraw(&mut self) {
        let title = if self.approval.is_some() || self.confirm.is_some() {
            "wick · waiting for approval"
        } else if self.turn_started.is_some() || self.compacting {
            "wick · working"
        } else {
            "wick · idle"
        };
        if title != self.title {
            terminal::set_title(title);
            self.title = title;
        }
        let finished = std::mem::take(&mut self.finished);
        let live = view::live(self);
        self.screen.draw(&finished, &live);
    }

    /// Ctrl+Z: the live area goes away before the shell takes over, and comes back on `fg`.
    fn suspend(&mut self) {
        self.screen.close();
        terminal::suspend();
        self.title = "";
    }

    fn goodbye(&self) {
        let session = self
            .session
            .as_ref()
            .and_then(|session| session.agent.session.as_ref())
            .filter(|log| log.is_saved())
            .map(|log| log.path.display().to_string());
        if let Some(path) = session {
            println!(
                "{}",
                self.painter
                    .paint(Color::Dim, &format!("session saved in {path}"))
            );
        }
    }
}
