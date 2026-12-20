//! `wick` with no prompt: a conversation in the terminal with the input pinned at the bottom.

mod editor;
mod host;
mod keys;
mod screen;
mod status;
mod transcript;
mod view;

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use wick_agent::Agent;
use wick_agent::bus::Answer;
use wick_tools::ToolContext;
use wick_wire::Usage;

use crate::cli::Options;
use crate::render;
use crate::style::{Color, Painter};
use editor::Editor;
use host::{Message, Session};
use screen::Screen;

const TICK: Duration = Duration::from_millis(100);

/// A question from the agent that waits for a key.
struct Approval {
    reply: Sender<Answer>,
    tool: String,
    summary: String,
    asking_reason: bool,
}

/// What the last lines in the scrollback were, to space the next ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    Prompt,
    Answer,
    Work,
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
    model: String,
    mode: String,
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
    context: u64,
    update: Option<String>,
    opened: Instant,
    quit: bool,
}

pub fn run(options: &Options) -> ExitCode {
    let agent = match crate::run::prepare(options) {
        Ok(agent) => agent,
        Err(message) => {
            eprintln!("wick: {message}");
            return ExitCode::from(2);
        }
    };
    crate::welcome::show(true);
    let (sender, receiver) = channel();
    let mut interface = Interface::new(agent, options, sender.clone());
    if enable_raw_mode().is_err() {
        eprintln!("wick: this terminal does not support the interface; use wick -p");
        return ExitCode::from(2);
    }
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    restore_terminal_on_panic();
    let news = sender.clone();
    crate::update::check_in_background(move |text| {
        let _ = news.send(Message::Update(text));
    });
    read_keys(sender);
    interface.redraw();
    interface.event_loop(&receiver);
    interface.screen.close();
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    let _ = disable_raw_mode();
    interface.goodbye();
    ExitCode::SUCCESS
}

fn restore_terminal_on_panic() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        previous(info);
    }));
}

fn read_keys(sender: Sender<Message>) {
    std::thread::spawn(move || {
        while let Ok(event) = crossterm::event::read() {
            if sender.send(Message::Input(event)).is_err() {
                break;
            }
        }
    });
}

impl Interface {
    fn new(agent: Agent, options: &Options, sender: Sender<Message>) -> Self {
        let tools = ToolContext::new(agent.root.clone(), crate::paths::Paths::detect().spill())
            .with_cancel(Arc::clone(&agent.cancel));
        Self {
            screen: Screen::new(),
            painter: Painter::for_stdout(),
            editor: Editor::default(),
            cancel: Arc::clone(&agent.cancel),
            model: agent.target.model.clone(),
            mode: options.mode.clone().unwrap_or_else(|| "ask".into()),
            session: Some(Box::new(Session { agent, tools })),
            sender,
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
            context: 0,
            update: None,
            opened: Instant::now(),
            quit: false,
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
            self.redraw();
        }
    }

    fn handle(&mut self, message: Message) {
        match message {
            Message::Input(event) => keys::handle(self, &event),
            Message::Agent(event) => self.agent_event(event),
            Message::ToolDone {
                name,
                output,
                is_error,
            } => self.tool_done(&name, &output, is_error),
            Message::Update(text) => self.update = Some(text),
            Message::Approve {
                tool,
                summary,
                reply,
            } => {
                self.end_answer();
                self.approval = Some(Approval {
                    reply,
                    tool,
                    summary,
                    asking_reason: false,
                });
            }
            Message::TurnDone { session, end } => self.turn_done(session, &end),
        }
    }

    fn submit(&mut self) {
        let text = self.editor.submit();
        let prompt = text.trim();
        if prompt.is_empty() {
            return;
        }
        self.echo_prompt(prompt);
        self.previous = Some(Block::Prompt);
        if prompt.starts_with('/') {
            view::command(self, prompt);
            return;
        }
        let Some(session) = self.session.take() else {
            return;
        };
        self.cancel.store(false, Ordering::Relaxed);
        self.turn_started = Some(Instant::now());
        self.turns += 1;
        self.turn_tokens = 0;
        self.streamed_characters = 0;
        self.running_tool = None;
        host::start_turn(session, prompt.to_owned(), self.sender.clone());
    }

    /// The prompt on a shaded band, so each request stands out in the scrollback.
    fn echo_prompt(&mut self, prompt: &str) {
        let width = screen::terminal_width().saturating_sub(1);
        let flat = prompt.replace('\n', " ↵ ");
        let band = |text: String| {
            let padding = width.saturating_sub(screen::visible_width(&text));
            self.painter
                .on(Color::Shade, &format!("{text}{}", " ".repeat(padding)))
        };
        let mut lines = vec![band(String::new())];
        for (index, piece) in crate::markdown::wrap_plain(&flat, width.saturating_sub(3))
            .into_iter()
            .enumerate()
        {
            let mark = if index == 0 { "› " } else { "  " };
            lines.push(band(format!("{mark}{piece}")));
        }
        lines.push(band(String::new()));
        self.finished.extend(lines);
    }

    fn answer(&mut self, answer: Answer) {
        let Some(approval) = self.approval.take() else {
            return;
        };
        if let Answer::No { reason } = &answer {
            let line = render::tool_line(self.painter, &approval.tool, &approval.summary);
            let note = if reason.is_empty() {
                "declined".to_owned()
            } else {
                format!("declined: {reason}")
            };
            self.finished
                .push(format!("{line}  {}", self.painter.paint(Color::Dim, &note)));
        }
        let _ = approval.reply.send(answer);
    }

    fn interrupt(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.answer(Answer::No {
            reason: "the user stopped the turn".into(),
        });
    }

    fn redraw(&mut self) {
        let finished = std::mem::take(&mut self.finished);
        let live = view::live(self);
        self.screen.draw(&finished, &live);
    }

    fn goodbye(&self) {
        let session = self
            .session
            .as_ref()
            .and_then(|session| session.agent.session.as_ref())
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
