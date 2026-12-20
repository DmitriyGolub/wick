//! The thread that writes to the chat: answers in pieces, tool lines gathered in one message
//! that grows by edits, questions with buttons, at a pace Telegram accepts.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::telegram::Telegram;
use super::text::{MESSAGE_LIMIT, escape, split};

/// Edits of the tool message come at most this often, under Telegram's one message a second.
const EDIT_EVERY: Duration = Duration::from_secs(1);
/// Tool lines start a new message once the current one is this long.
const WORK_MESSAGE_CHARS: usize = 3500;

/// What the interface and the poller ask the outbox to say.
pub enum Outgoing {
    /// The paired chat; nothing reaches the chat before it is known.
    Chat(i64),
    /// A note to a chat that is not paired yet, during pairing only.
    Reply {
        chat: i64,
        text: String,
    },
    Text(String),
    /// Tool output, shown as preformatted text.
    Output(String),
    Tool(String),
    Ask {
        approval: u64,
        question: String,
    },
    Settled {
        approval: u64,
        outcome: String,
        button: Option<String>,
    },
    Button {
        query: String,
        text: String,
    },
    /// Sends what is waiting, then reports on the sender.
    Close(Sender<()>),
}

#[derive(Default)]
struct Work {
    message: Option<i64>,
    lines: Vec<String>,
    changed: bool,
}

struct Outbox {
    telegram: Telegram,
    chat: Option<i64>,
    work: Work,
    questions: BTreeMap<u64, (i64, String)>,
    last_edit: Instant,
}

pub fn spawn(telegram: Telegram, receiver: Receiver<Outgoing>) {
    std::thread::spawn(move || {
        let outbox = Outbox {
            telegram,
            chat: None,
            work: Work::default(),
            questions: BTreeMap::new(),
            last_edit: Instant::now(),
        };
        outbox.run(&receiver);
    });
}

impl Outbox {
    fn run(mut self, receiver: &Receiver<Outgoing>) {
        loop {
            match receiver.recv_timeout(EDIT_EVERY) {
                Ok(Outgoing::Close(done)) => {
                    self.flush_work();
                    let _ = done.send(());
                    return;
                }
                Ok(item) => self.take(item),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.flush_work();
                    return;
                }
            }
            if self.work.changed && self.last_edit.elapsed() >= EDIT_EVERY {
                self.flush_work();
            }
        }
    }

    fn take(&mut self, item: Outgoing) {
        match item {
            Outgoing::Chat(chat) => self.chat = Some(chat),
            Outgoing::Reply { chat, text } => {
                let _ = self.telegram.send(chat, &escape(&text), None);
            }
            Outgoing::Tool(line) => self.add_tool_line(line),
            Outgoing::Text(text) => self.send_pieces(&text, false),
            Outgoing::Output(text) => self.send_pieces(&text, true),
            Outgoing::Ask { approval, question } => self.ask(approval, question),
            Outgoing::Settled {
                approval,
                outcome,
                button,
            } => self.settle(approval, &outcome, button.as_deref()),
            Outgoing::Button { query, text } => {
                let _ = self.telegram.answer_button(&query, &text);
            }
            Outgoing::Close(done) => {
                let _ = done.send(());
            }
        }
    }

    fn add_tool_line(&mut self, line: String) {
        let length: usize = self.work.lines.iter().map(|line| line.len() + 1).sum();
        if length + line.len() > WORK_MESSAGE_CHARS {
            self.flush_work();
            self.work = Work::default();
        }
        self.work.lines.push(line);
        self.work.changed = true;
    }

    /// Sends or edits the tool message when new lines wait.
    fn flush_work(&mut self) {
        let Some(chat) = self.chat else {
            return;
        };
        if !self.work.changed {
            return;
        }
        let html = escape(&self.work.lines.join("\n"));
        match self.work.message {
            Some(message) => {
                let _ = self.telegram.edit(chat, message, &html);
            }
            None => self.work.message = self.telegram.send(chat, &html, None).ok(),
        }
        self.work.changed = false;
        self.last_edit = Instant::now();
    }

    /// Ends the tool message, so lines after what comes next start a new one below it.
    fn close_work(&mut self) {
        self.flush_work();
        self.work = Work::default();
    }

    fn send_pieces(&mut self, text: &str, preformatted: bool) {
        self.close_work();
        let Some(chat) = self.chat else {
            return;
        };
        for piece in split(text, MESSAGE_LIMIT) {
            let html = if preformatted {
                format!("<pre>{}</pre>", escape(&piece))
            } else {
                escape(&piece)
            };
            let _ = self.telegram.send(chat, &html, None);
        }
    }

    fn ask(&mut self, approval: u64, question: String) {
        self.close_work();
        let Some(chat) = self.chat else {
            return;
        };
        let html = escape(&question);
        if let Ok(message) = self.telegram.send(chat, &html, Some(buttons(approval))) {
            self.questions.insert(approval, (message, question));
        }
    }

    /// Answers the pressed button, if any, and puts the outcome in place of the buttons.
    fn settle(&mut self, approval: u64, outcome: &str, button: Option<&str>) {
        if let Some(query) = button {
            let _ = self.telegram.answer_button(query, outcome);
        }
        let (Some(chat), Some((message, question))) = (self.chat, self.questions.remove(&approval))
        else {
            return;
        };
        let html = escape(&format!("{question}\n{outcome}"));
        let _ = self.telegram.edit(chat, message, &html);
    }
}

/// Yes, Always and No under a question; the data names the question and the choice.
fn buttons(approval: u64) -> Value {
    let button = |text: &str, choice: &str| json!({"text": text, "callback_data": format!("a:{approval}:{choice}")});
    json!({"inline_keyboard": [[
        button("Yes", "y"),
        button("Always", "a"),
        button("No", "n"),
    ]]})
}
