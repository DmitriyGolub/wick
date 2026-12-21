//! The thread that writes to the chat. A turn gets one status message edited in place and one
//! answer that streams as a draft, or into a message edited in place where drafts are refused;
//! questions and pickers come with buttons. Edits and drafts go out at most once a second.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::html;
use super::live::{Live, Step, THINKING, Usage, WAITING, WRITING};
use super::telegram::Telegram;
use super::text::{MESSAGE_LIMIT, escape};

/// Edits and drafts go out at most this often, under Telegram's one a second for a chat.
pub const EDIT_EVERY: Duration = Duration::from_secs(1);
/// With nothing new but the clock, the status is edited this often.
const SPIN_EVERY: Duration = Duration::from_secs(3);
/// A turn without steps gets a status message only after this long.
const STATUS_AFTER: Duration = Duration::from_secs(2);
const TYPING_EVERY: Duration = Duration::from_millis(4500);
const TICK: Duration = Duration::from_millis(200);
/// An answer longer than this many messages comes as its first message and a file.
const ANSWER_MESSAGES: usize = 3;
/// Keys of approval questions start with this.
pub const APPROVAL: &str = "approval:";
pub const SEEN: &str = "👀";
pub const DONE: &str = "👍";
pub const FAILED: &str = "👎";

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
    Html(String),
    React {
        message: i64,
        emoji: &'static str,
    },
    TurnStart {
        prompt_message: Option<i64>,
        echo: Option<String>,
    },
    Phase(String),
    Step(Step),
    Usage(Usage),
    Answer(String),
    AnswerReset,
    TurnEnd(Option<String>),
    /// A message with buttons, kept under `key` so the choice can replace it.
    Buttons {
        key: String,
        html: String,
        keyboard: Value,
    },
    /// Puts `html` in place of the message under `key`; its buttons go away.
    Settled {
        key: String,
        html: String,
        button: Option<(String, String)>,
    },
    Document {
        name: String,
        contents: String,
        caption: String,
    },
    Button {
        query: String,
        text: String,
    },
    /// Ends a running turn with `farewell`, or says it, then reports on the sender.
    Close {
        farewell: String,
        done: Sender<()>,
    },
}

struct Outbox {
    telegram: Telegram,
    chat: Option<i64>,
    live: Option<Live>,
    turns: i64,
    buttons: BTreeMap<String, i64>,
    last_edit: Option<Instant>,
    last_status: Instant,
    last_typing: Option<Instant>,
    drafts_refused: bool,
}

pub fn spawn(telegram: Telegram, receiver: Receiver<Outgoing>) {
    std::thread::spawn(move || {
        let outbox = Outbox {
            telegram,
            chat: None,
            live: None,
            turns: 0,
            buttons: BTreeMap::new(),
            last_edit: None,
            last_status: Instant::now(),
            last_typing: None,
            drafts_refused: false,
        };
        outbox.run(&receiver);
    });
}

impl Outbox {
    fn run(mut self, receiver: &Receiver<Outgoing>) {
        loop {
            match receiver.recv_timeout(TICK) {
                Ok(Outgoing::Close { farewell, done }) => {
                    self.farewell(&farewell);
                    let _ = done.send(());
                    return;
                }
                Ok(item) => self.take(item),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    self.end_turn(Some("remote control stopped"));
                    return;
                }
            }
            self.tick();
        }
    }

    fn take(&mut self, item: Outgoing) {
        match item {
            Outgoing::Chat(chat) => self.chat = Some(chat),
            Outgoing::Reply { chat, text } => {
                let _ = self.telegram.send(chat, &escape(&text), None);
            }
            Outgoing::Text(text) => self.send_answer(&text),
            Outgoing::Html(html) => {
                let _ = self.send(&html, None);
            }
            Outgoing::React { message, emoji } => self.react(Some(message), emoji),
            Outgoing::TurnStart {
                prompt_message,
                echo,
            } => self.start_turn(prompt_message, echo),
            Outgoing::TurnEnd(problem) => self.end_turn(problem.as_deref()),
            Outgoing::Buttons {
                key,
                html,
                keyboard,
            } => self.buttons(key, &html, keyboard),
            Outgoing::Settled { key, html, button } => self.settle(&key, &html, button),
            Outgoing::Document {
                name,
                contents,
                caption,
            } => self.document(&name, &contents, &caption),
            Outgoing::Button { query, text } => {
                let _ = self.telegram.answer_button(&query, &text);
            }
            Outgoing::Close { done, .. } => {
                let _ = done.send(());
            }
            Outgoing::Step(step) => {
                if let Some(live) = self.live.as_mut() {
                    live.steps.push(step);
                    live.set_phase(THINKING);
                    live.status_changed = true;
                }
            }
            other => self.change_turn(other),
        }
    }

    fn farewell(&mut self, farewell: &str) {
        if self.live.is_some() {
            self.end_turn(Some(farewell));
        } else if !farewell.is_empty() {
            let _ = self.send(&escape(farewell), None);
        }
    }

    /// News about the running turn; a turn the outbox has not seen start, as one running when
    /// remote control began, starts here.
    fn change_turn(&mut self, item: Outgoing) {
        if self.live.is_none() {
            self.start_turn(None, None);
        }
        let Some(live) = self.live.as_mut() else {
            return;
        };
        match item {
            Outgoing::Phase(phase) => live.set_phase(&phase),
            Outgoing::Usage(usage) => {
                live.status_changed |= live.usage != usage;
                live.usage = usage;
            }
            Outgoing::Answer(delta) => {
                live.answer.push_str(&delta);
                live.answer_changed = true;
                live.set_phase(WRITING);
            }
            Outgoing::AnswerReset => self.drop_answer(),
            _ => {}
        }
    }

    fn start_turn(&mut self, prompt_message: Option<i64>, echo: Option<String>) {
        if self.live.is_some() {
            self.end_turn(None);
        }
        self.turns += 1;
        self.react(prompt_message, SEEN);
        self.live = Some(Live::new(self.turns, prompt_message, echo));
    }

    /// The text before a tool call is not the answer: its draft or message goes away.
    fn drop_answer(&mut self) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        live.answer.clear();
        live.answer_changed = false;
        if let (Some(chat), Some(message)) = (self.chat, live.answer_message.take()) {
            let _ = self.telegram.delete(chat, message);
        }
    }

    /// One write a tick at most: the answer while it streams, else the status.
    fn tick(&mut self) {
        let (Some(chat), Some(live)) = (self.chat, self.live.as_ref()) else {
            return;
        };
        if live.answer_changed && self.may_edit() {
            self.stream_answer(chat);
            return;
        }
        let quiet = if live.status_changed {
            EDIT_EVERY
        } else {
            SPIN_EVERY
        };
        let writing = live.phase == WRITING;
        let waiting = live.phase == WAITING;
        let first = live.status_message.is_none()
            && (!live.steps.is_empty() || (live.elapsed() >= STATUS_AFTER && !writing));
        let again = live.status_message.is_some()
            && !writing
            && self.last_status.elapsed() >= quiet
            && self.may_edit();
        if first || again {
            self.show_status(chat);
        }
        if !writing
            && !waiting
            && self
                .last_typing
                .is_none_or(|last| last.elapsed() >= TYPING_EVERY)
        {
            self.last_typing = Some(Instant::now());
            let _ = self.telegram.typing(chat);
        }
    }

    fn may_edit(&self) -> bool {
        self.last_edit
            .is_none_or(|last| last.elapsed() >= EDIT_EVERY)
    }

    /// Waits until an edit is allowed again; the outbox has its own thread.
    fn pace(&mut self) {
        if let Some(last) = self.last_edit {
            std::thread::sleep(EDIT_EVERY.saturating_sub(last.elapsed()));
        }
        self.last_edit = Some(Instant::now());
    }

    fn show_status(&mut self, chat: i64) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let html = live.status_html();
        live.status_changed = false;
        self.last_status = Instant::now();
        match live.status_message {
            Some(message) => {
                self.last_edit = Some(Instant::now());
                let _ = self.telegram.edit(chat, message, &html, None);
            }
            None => live.status_message = self.telegram.send(chat, &html, None).ok(),
        }
    }

    fn stream_answer(&mut self, chat: i64) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        live.answer_changed = false;
        let pieces = html::pieces(&live.answer, MESSAGE_LIMIT);
        let Some(tail) = pieces.last() else {
            return;
        };
        self.last_edit = Some(Instant::now());
        if !self.drafts_refused {
            match self.telegram.draft(chat, live.draft, tail) {
                Ok(()) => return,
                Err(error) if error.message.starts_with("network") => return,
                Err(_) => self.drafts_refused = true,
            }
        }
        match live.answer_message {
            Some(message) => {
                let _ = self.telegram.edit(chat, message, tail, None);
            }
            None => live.answer_message = self.telegram.send(chat, tail, None).ok(),
        }
    }

    fn end_turn(&mut self, problem: Option<&str>) {
        let Some(live) = self.live.take() else {
            return;
        };
        let Some(chat) = self.chat else {
            return;
        };
        let answer = live.answer.trim().to_owned();
        let reported = match live.status_message {
            Some(message) if live.steps.is_empty() && problem.is_none() => {
                let _ = self.telegram.delete(chat, message);
                false
            }
            Some(message) => {
                self.pace();
                let summary = live.summary(problem);
                let _ = self.telegram.edit(chat, message, &summary, None);
                true
            }
            None => false,
        };
        let text = match (problem, reported) {
            (Some(problem), false) if answer.is_empty() => format!("✗ {problem}"),
            (Some(problem), false) => format!("{answer}\n\n✗ {problem}"),
            (None, false) if answer.is_empty() => "✓ done".to_owned(),
            _ => answer,
        };
        self.finish_answer(chat, live.answer_message, &text);
        let emoji = if problem.is_some() { FAILED } else { DONE };
        self.react(live.prompt_message, emoji);
    }

    /// The whole answer, in the streamed message first when there is one; a very long one comes
    /// as its first message and a file.
    fn finish_answer(&mut self, chat: i64, streamed: Option<i64>, text: &str) {
        let mut pieces = html::pieces(text, MESSAGE_LIMIT);
        let long = pieces.len() > ANSWER_MESSAGES;
        if long {
            pieces.truncate(1);
            if let Some(first) = pieces.first_mut() {
                first.push_str("\n<i>… the whole answer is in the file below</i>");
            }
        }
        let mut pieces = pieces.into_iter();
        if let Some(message) = streamed {
            match pieces.next() {
                Some(first) => {
                    self.pace();
                    let _ = self.telegram.edit(chat, message, &first, None);
                }
                None => {
                    let _ = self.telegram.delete(chat, message);
                }
            }
        }
        for piece in pieces {
            let _ = self.send(&piece, None);
        }
        if long {
            self.document("answer.md", text, "");
        }
    }

    fn send_answer(&mut self, text: &str) {
        let Some(chat) = self.chat else {
            return;
        };
        for piece in html::pieces(text, MESSAGE_LIMIT) {
            let _ = self.telegram.send(chat, &piece, None);
        }
    }

    fn send(&mut self, html: &str, keyboard: Option<Value>) -> Option<i64> {
        let chat = self.chat?;
        self.last_typing = None;
        self.telegram.send(chat, html, keyboard).ok()
    }

    fn react(&self, message: Option<i64>, emoji: &str) {
        if let (Some(chat), Some(message)) = (self.chat, message) {
            let _ = self.telegram.react(chat, message, emoji);
        }
    }

    fn buttons(&mut self, key: String, html: &str, keyboard: Value) {
        if key.starts_with(APPROVAL)
            && let Some(live) = self.live.as_mut()
        {
            live.set_phase(WAITING);
        }
        if let Some(message) = self.send(html, Some(keyboard)) {
            self.buttons.insert(key, message);
        }
    }

    /// Answers the pressed button, if any, and puts the outcome in place of the buttons.
    fn settle(&mut self, key: &str, html: &str, button: Option<(String, String)>) {
        if let Some((query, text)) = button {
            let _ = self.telegram.answer_button(&query, &text);
        }
        if key.starts_with(APPROVAL)
            && let Some(live) = self.live.as_mut()
        {
            live.set_phase(THINKING);
        }
        let (Some(chat), Some(message)) = (self.chat, self.buttons.remove(key)) else {
            return;
        };
        self.pace();
        let _ = self.telegram.edit(chat, message, html, None);
    }

    fn document(&mut self, name: &str, contents: &str, caption: &str) {
        let Some(chat) = self.chat else {
            return;
        };
        let _ = self
            .telegram
            .send_document(chat, name, contents.as_bytes(), caption);
    }
}
