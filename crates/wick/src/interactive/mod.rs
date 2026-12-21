//! `wick` with no prompt: a conversation in the terminal with the input pinned at the bottom.

mod agents_panel;
mod approval;
mod asks;
mod assist;
mod browser_view;
mod clipboard;
mod commands;
mod compaction;
mod completion;
mod context;
mod cost;
mod diff;
mod directories;
mod doctor;
mod echo;
mod editor;
mod explore;
mod external;
mod footer;
mod help;
mod host;
mod info;
mod jobs_view;
mod keys;
mod marks;
mod mcp_view;
mod memory;
mod mode;
mod models;
mod onboarding;
mod open;
mod pager;
mod permissions;
mod phone;
mod plan_view;
mod pr_comments;
mod preview;
mod program_status;
mod release;
mod remote;
mod replay;
mod rewind;
mod screen;
mod sessions;
mod settings;
mod share;
mod side;
mod skills;
mod spending;
mod state;
mod status;
mod statusline;
mod style;
mod terminal;
mod terminal_setup;
mod transcript;
mod turns;
mod undo;
mod view;
mod vim;
mod workflows;
mod working;

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

use crate::cli::Options;
use crate::style::{Color, Painter};
use editor::Editor;
use host::{Message, Session};
use screen::Screen;
use state::{
    Approval, Block, Completion, Hints, Meter, Model, Modes, Services, Stream, Thinking, Turn,
};

const TICK: Duration = Duration::from_millis(100);
const KEY_POLL: Duration = Duration::from_millis(50);

/// What is on screen and what the user is doing right now.
struct Interface {
    screen: Screen,
    /// The project folder the session works in.
    root: std::path::PathBuf,
    painter: Painter,
    editor: Editor,
    completion: Completion,
    session: Option<Box<Session>>,
    sender: Sender<Message>,
    model: Model,
    modes: Modes,
    turn: Turn,
    stream: Stream,
    meter: Meter,
    services: Services,
    hints: Hints,
    finished: Vec<String>,
    approval: Option<Approval>,
    confirm: Option<undo::Confirm>,
    queued: Vec<String>,
    images: Vec<wick_wire::BlobRef>,
    shell_notes: Vec<String>,
    pending: Option<keys::Pending>,
    /// The `/workflows` run going on now.
    workflow: Option<workflows::Run>,
    /// The subagents, workflow steps and background commands under the footer.
    agents: agents_panel::Agents,
    /// What the session spent, by model and kind, kept in the spend ledger too.
    spending: spending::Spending,
    title: String,
    quit: bool,
    exit_status: u8,
}

pub fn run(options: &Options) -> ExitCode {
    let setup = match crate::setup::prepare(options, true) {
        Ok(setup) => setup,
        Err(message) => {
            eprintln!("wick: {message}");
            return ExitCode::from(2);
        }
    };
    settings::apply(&crate::config::load_or_default());
    crate::welcome::show(true, Some(&setup.model_line));
    let (sender, receiver) = channel();
    let mut interface = Interface::new(setup, sender.clone());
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
    read_keys(sender, Arc::clone(&interface.services.keys_paused));
    models::detect_window(&mut interface);
    if interface
        .session
        .as_ref()
        .is_some_and(|session| !session.agent.history.is_empty())
    {
        interface.replay();
    } else if options.resume == Some(crate::cli::Resume::Choose(None)) {
        sessions::list_sessions(&mut interface);
    }
    if options.remote {
        remote::start(&mut interface);
    }
    onboarding::first_run(&mut interface);
    if let Some(prompt) = &options.opening {
        interface.start(prompt);
    }
    interface.redraw();
    interface.event_loop(&receiver);
    remote::close(&mut interface);
    interface.screen.close();
    terminal::leave();
    interface.services.mcp.servers.shutdown();
    interface.services.jobs.kill_all();
    wick_tools::stop_all();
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

/// What runs beside the conversation, shared with the tools.
fn services(
    tools: &wick_tools::ToolContext,
    requests: wick_wire::RequestGate,
    mcp: crate::mcp::Mcp,
    config: &crate::config::Config,
) -> Services {
    Services {
        skills: Arc::clone(&tools.skills),
        keys_paused: Arc::new(AtomicBool::new(false)),
        requests,
        mcp,
        media: Arc::clone(&tools.media),
        progress: Arc::clone(&tools.progress),
        jobs: Arc::clone(&tools.jobs),
        browser: Arc::clone(&tools.browser),
        plan: Arc::clone(&tools.plan),
        remote: None,
        update: None,
        statusline: statusline::StatusLine::load(config),
    }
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

impl Interface {
    fn new(setup: crate::setup::Setup, sender: Sender<Message>) -> Self {
        let crate::setup::Setup {
            agent, tools, mcp, ..
        } = setup;
        let tools = Arc::new(tools);
        let mcp_servers = mcp.servers.clone();
        let config = crate::config::load_or_default();
        let services = services(&tools, agent.client.gate().clone(), mcp, &config);
        let mut interface = Self {
            screen: Screen::new(),
            root: agent.root.clone(),
            painter: Painter::for_stdout(),
            editor: vim::with_saved(Editor::with_history(
                crate::paths::Paths::detect().input_history(&agent.root),
            )),
            completion: Completion::default(),
            model: Model {
                name: agent.target.model.clone(),
                ..Model::default()
            },
            modes: Modes {
                current: agent.permissions.mode.name().into(),
                ..Modes::default()
            },
            turn: Turn {
                cancel: Arc::clone(&agent.cancel),
                ..Turn::default()
            },
            stream: Stream {
                full_thinking: config.interface.full_thinking(),
                ..Stream::default()
            },
            meter: Meter {
                requests: cost::Requests::from_config(&config),
                ..Meter::default()
            },
            services,
            hints: Hints::default(),
            session: Some(Session::start(agent, tools, mcp_servers)),
            sender,
            finished: Vec::new(),
            approval: None,
            confirm: None,
            queued: Vec::new(),
            images: Vec::new(),
            shell_notes: Vec::new(),
            pending: None,
            workflow: None,
            agents: agents_panel::Agents::default(),
            spending: spending::Spending::load(&crate::paths::Paths::detect().state),
            title: String::new(),
            quit: false,
            exit_status: 0,
        };
        if let Some(session) = &interface.session {
            interface.modes.requested = Arc::clone(&session.requested_mode);
        }
        interface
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
            program_status::report(self);
            self.redraw();
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Input(crossterm::event::Event::FocusGained) => terminal::focus_changed(true),
            Message::Input(crossterm::event::Event::FocusLost) => terminal::focus_changed(false),
            Message::Input(event) => keys::handle(self, &event),
            Message::Agent(event) => self.agent_event(event),
            Message::ToolDone(result) => self.tool_done(result),
            Message::Update(text) => self.services.update = Some(text),
            Message::Models(found) => models::answered(self, found),
            Message::Signal(signal) => {
                self.turn.cancel.store(true, Ordering::Relaxed);
                self.exit_status = u8::try_from(128 + signal).unwrap_or(1);
                self.quit = true;
            }
            Message::Model(facts) => {
                self.model.window = facts.window.or(self.model.window);
                self.model.sees_images = facts.sees_images;
            }
            Message::Price(price) => self.meter.price = price,
            Message::StatusLine(lines) => statusline::answered(self, lines),
            Message::Approve {
                tool,
                summary,
                preview,
                reply,
            } => {
                self.end_answer();
                let question = remote::question(&tool, &summary, &preview);
                self.tell_phone(|remote| remote.ask(&question));
                terminal::notify(&format!("wick: {tool} is waiting for approval"));
                self.approval = Some(Approval {
                    reply,
                    tool,
                    summary,
                    preview,
                    asking_reason: false,
                    selected: 0,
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
            Message::LocalServer(target) => onboarding::local_server_found(self, *target),
            Message::Background(finish) => finish(self),
        }
    }

    fn redraw(&mut self) {
        let state = if self.approval.is_some() || self.confirm.is_some() {
            settings::Activity::Approval
        } else if self.turn.started.is_some() || self.turn.compacting {
            settings::Activity::Working
        } else {
            settings::Activity::Idle
        };
        let title = settings::title(&self.root, state);
        if title != self.title {
            terminal::set_title(&title);
            self.title = title;
        }
        statusline::refresh(self);
        spending::remember_session(self);
        let finished = std::mem::take(&mut self.finished);
        self.printed(&finished);
        let live = view::live(self);
        self.screen.draw(&finished, &live);
    }

    /// Ctrl+Z: the live area goes away before the shell takes over, and comes back on `fg`.
    fn suspend(&mut self) {
        self.screen.close();
        terminal::suspend();
        self.title.clear();
    }

    fn goodbye(&self) {
        let session = self
            .session
            .as_ref()
            .and_then(|session| session.agent.session.as_ref())
            .filter(|log| log.is_saved())
            .and_then(|log| log.path.file_stem())
            .map(|id| id.to_string_lossy().into_owned());
        if let Some(id) = session {
            println!(
                "{}",
                self.painter.paint(
                    Color::Dim,
                    &format!("wick -r {id} continues this conversation")
                )
            );
        }
    }
}
