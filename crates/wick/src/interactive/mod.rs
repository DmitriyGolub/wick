//! `wick` with no prompt: a conversation in the terminal with the input pinned at the bottom.

mod editor;
mod host;
mod keys;
mod screen;
mod view;

use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use wick_agent::bus::{AgentEvent, Answer};
use wick_agent::{Agent, TurnEnd};
use wick_tools::ToolContext;
use wick_wire::{StreamEvent, Usage, WireError};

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
    turn_started: Option<Instant>,
    approval: Option<Approval>,
    usage: Usage,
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
            turn_started: None,
            approval: None,
            usage: Usage::default(),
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
            Message::Edited(output) => {
                let lines = render::diff_lines(self.painter, &output);
                self.finished.extend(lines);
            }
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

    fn agent_event(&mut self, event: AgentEvent) {
        match event {
            AgentEvent::Stream(StreamEvent::TextDelta(text)) => self.answer_text(&text),
            AgentEvent::ToolStart { name, summary, .. } => {
                self.end_answer();
                self.finished
                    .push(render::tool_line(self.painter, &name, &summary));
            }
            AgentEvent::ToolEnd { is_error: true, .. } => {
                self.finished.push(render::failed_line(self.painter));
            }
            AgentEvent::Notice(text) => {
                self.end_answer();
                self.finished.push(render::notice_line(self.painter, &text));
            }
            AgentEvent::TurnEnd { usage, elapsed_ms } => {
                self.end_answer();
                self.usage.add(usage);
                self.finished
                    .push(render::finish_line(self.painter, usage, elapsed_ms));
                self.finished.push(String::new());
            }
            _ => {}
        }
    }

    fn answer_text(&mut self, text: &str) {
        let text = if self.in_answer || !self.partial.is_empty() {
            text
        } else {
            text.trim_start_matches('\n')
        };
        self.partial.push_str(text);
        while let Some(end) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=end).collect();
            let line = self.answer_prefix() + line.trim_end_matches('\n');
            self.finished.push(line);
        }
    }

    fn answer_prefix(&mut self) -> String {
        if self.in_answer {
            "  ".into()
        } else {
            self.in_answer = true;
            format!("{} ", self.painter.paint(Color::Leaf, render::ANSWER_MARK))
        }
    }

    fn end_answer(&mut self) {
        let rest = std::mem::take(&mut self.partial);
        if !rest.trim().is_empty() {
            let line = self.answer_prefix() + rest.trim_end();
            self.finished.push(line);
        }
        self.in_answer = false;
    }

    fn turn_done(&mut self, session: Box<Session>, end: &TurnEnd) {
        self.end_answer();
        let problem = match end {
            TurnEnd::Answered { .. } => None,
            TurnEnd::Cancelled => Some("stopped".to_owned()),
            TurnEnd::StepLimit => Some("stopped after too many steps".to_owned()),
            TurnEnd::Failed(WireError::Permanent { message, hint }) => {
                Some(format!("{message} · {hint}"))
            }
            TurnEnd::Failed(WireError::Transient { message, .. }) => {
                Some(format!("{message} · gave up after retries"))
            }
        };
        if let Some(problem) = problem {
            if self.finished.last().is_some_and(String::is_empty) {
                self.finished.pop();
            }
            let line = format!(
                "{} {}",
                self.painter.paint(Color::Rose, render::FAILED_MARK),
                self.painter.paint(Color::Rose, &problem)
            );
            self.finished.push(line);
            self.finished.push(String::new());
        }
        self.session = Some(session);
        self.turn_started = None;
        self.approval = None;
    }

    fn submit(&mut self) {
        let text = self.editor.submit();
        let prompt = text.trim();
        if prompt.is_empty() {
            return;
        }
        let echo = format!(
            "{} {}",
            self.painter.paint(Color::Dim, "›"),
            prompt.replace('\n', " ↵ ")
        );
        self.finished.push(echo);
        if prompt.starts_with('/') {
            view::command(self, prompt);
            return;
        }
        let Some(session) = self.session.take() else {
            return;
        };
        self.cancel.store(false, Ordering::Relaxed);
        self.turn_started = Some(Instant::now());
        host::start_turn(session, prompt.to_owned(), self.sender.clone());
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
