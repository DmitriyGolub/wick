//! Remote control through a Telegram bot: one thread reads the paired chat by long polling,
//! another writes to it, and the interface talks to both through channels, so the frame loop
//! never waits for the network.

mod buttons;
mod html;
mod live;
mod outbox;
mod poll;
mod telegram;
mod text;

use std::hash::{BuildHasher, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use wick_agent::bus::Answer;

use buttons::{approval_buttons, pick_buttons, question_html};
use outbox::{APPROVAL, Outgoing};
pub use poll::PAIRING_TIME;
use poll::Poller;
pub use telegram::API;
use telegram::Telegram;
pub use text::{call_line, cut, escape};

/// How long one `getUpdates` waits for news before asking again.
pub const POLL_SECONDS: u64 = 25;
const FAREWELL_WAIT: Duration = Duration::from_secs(2);
const OUTPUT_CHARS: usize = 1500;
const OUTPUT_LINES: usize = 20;
const REMEMBERED_PROMPTS: usize = 20;
/// The reaction on a prompt that waits for the running turn.
const QUEUED: &str = "🫡";

/// The commands Telegram lists in the chat's menu.
pub const COMMANDS: &[(&str, &str)] = &[
    ("status", "model, mode, context and what runs now"),
    ("stop", "stop the running turn, like Esc"),
    ("mode", "show or switch the permission mode"),
    ("model", "pick the model"),
    ("new", "start a new conversation"),
    ("undo", "take back the last turn"),
    ("unpair", "forget this chat; wick asks for a new code"),
    ("help", "what this chat can do"),
];

/// A button under a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Yes,
    Always,
    No,
}

/// What a pressed button asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Press {
    Approval {
        approval: u64,
        choice: Choice,
    },
    /// A value picked from a list wick sent, such as a model or a mode.
    Pick {
        list: String,
        value: String,
    },
}

/// What comes from the chat, or about it.
#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    Started {
        bot: String,
    },
    Failed(String),
    Notice(String),
    Paired {
        chat: i64,
    },
    PairingClosed(String),
    Prompt {
        text: String,
        message: i64,
    },
    Command {
        name: String,
        argument: String,
        message: i64,
    },
    Button {
        press: Press,
        query: String,
    },
}

pub struct Settings {
    pub api: String,
    pub token: String,
    /// The chat paired before; without one, a new code is made.
    pub chat: Option<i64>,
    pub full_output: bool,
    pub wait_seconds: u64,
}

/// A question to the phone: what would run and a preview of it.
pub struct Question {
    pub title: String,
    pub call: String,
    /// A diff or a whole command, shown cut, with the rest in a file.
    pub preview: Option<String>,
    pub file_name: String,
    pub always: bool,
}

/// The interface's side of a running remote: what is on, and the way to the chat.
pub struct Remote {
    pub bot: Option<String>,
    pub chat: Option<i64>,
    pub code: Option<String>,
    full_output: bool,
    outbox: Sender<Outgoing>,
    stop: Arc<AtomicBool>,
    asked: u64,
    /// The question waiting on the phone's buttons, and its text.
    pub pending: Option<u64>,
    question: String,
    /// Prompts from the phone not started yet, with their messages.
    prompts: Vec<(String, i64)>,
    /// What the session had cost when the turn started, for the turn's own cost.
    pub spent_before: f64,
    /// The models the last `/model` list showed, by their buttons' numbers.
    pub models: Vec<String>,
    /// `/model` was sent from the phone and waits for the providers.
    pub wants_models: bool,
}

impl Remote {
    pub fn start(settings: &Settings, deliver: impl Fn(Incoming) -> bool + Send + 'static) -> Self {
        let telegram = Telegram::new(&settings.api, &settings.token);
        let (sender, receiver) = channel();
        outbox::spawn(telegram.clone(), receiver);
        if let Some(chat) = settings.chat {
            let _ = sender.send(Outgoing::Chat(chat));
        }
        let code = settings.chat.is_none().then(pairing_code);
        let stop = Arc::new(AtomicBool::new(false));
        Poller {
            telegram,
            chat: settings.chat,
            code: code.clone(),
            wait_seconds: settings.wait_seconds,
            stop: Arc::clone(&stop),
            outbox: sender.clone(),
            deliver: Box::new(deliver),
        }
        .spawn();
        Self {
            bot: None,
            chat: settings.chat,
            code,
            full_output: settings.full_output,
            outbox: sender,
            stop,
            asked: 0,
            pending: None,
            question: String::new(),
            prompts: Vec::new(),
            spent_before: 0.0,
            models: Vec::new(),
            wants_models: false,
        }
    }

    /// Ends a running turn with `farewell`, or says it, and waits a little for it to go out,
    /// for when wick quits. Dropping the remote also sends what is queued, without waiting.
    pub fn close(self, farewell: &str) {
        let (done, finished) = channel();
        let farewell = farewell.to_owned();
        if self.send(Outgoing::Close { farewell, done }) {
            let _ = finished.recv_timeout(FAREWELL_WAIT);
        }
    }

    pub fn paired(&mut self, chat: i64) {
        self.chat = Some(chat);
        self.code = None;
    }

    fn send(&self, item: Outgoing) -> bool {
        self.outbox.send(item).is_ok()
    }

    /// Plain text, or markdown, as one or more messages.
    pub fn say(&self, text: &str) {
        self.send(Outgoing::Text(text.to_owned()));
    }

    /// Preformatted text, such as a table, in one message.
    pub fn say_preformatted(&self, text: &str) {
        self.send(Outgoing::Html(format!("<pre>{}</pre>", text::escape(text))));
    }

    pub fn react(&self, message: i64, emoji: &'static str) {
        self.send(Outgoing::React { message, emoji });
    }

    pub fn answer_button(&self, query: String, text: &str) {
        let text = text.to_owned();
        self.send(Outgoing::Button { query, text });
    }

    /// A prompt from the phone; `queued` says it waits for the running turn.
    pub fn prompt_received(&mut self, text: &str, message: i64, queued: bool) {
        self.prompts.push((text.to_owned(), message));
        if self.prompts.len() > REMEMBERED_PROMPTS {
            self.prompts.remove(0);
        }
        if queued {
            self.react(message, QUEUED);
        }
    }

    /// A turn starts; a prompt typed in the terminal shows on top of its status.
    pub fn turn_started(&mut self, prompt: &str) {
        let from_phone = self.prompts.iter().position(|(text, _)| text == prompt);
        let (prompt_message, echo) = match from_phone {
            Some(index) => (Some(self.prompts.remove(index).1), None),
            None => (None, Some(prompt.to_owned())),
        };
        self.send(Outgoing::TurnStart {
            prompt_message,
            echo,
        });
    }

    /// Text the model streams; only what follows the last tool call is the answer.
    pub fn text(&self, delta: &str) {
        self.send(Outgoing::Answer(delta.to_owned()));
    }

    pub fn tool_started(&self, name: &str, summary: &str) {
        self.send(Outgoing::AnswerReset);
        self.send(Outgoing::Phase(text::phase(name, summary)));
    }

    pub fn tool_done(&self, name: &str, summary: &str, output: &str, is_error: bool) {
        let line = text::call_line(name, summary);
        self.send(Outgoing::Step(live::Step {
            line,
            failed: is_error,
        }));
        if self.full_output && !output.trim().is_empty() {
            self.output(name, output);
        }
    }

    /// Tool output: short output in a message, longer in a file.
    fn output(&self, name: &str, output: &str) {
        if output.lines().count() <= OUTPUT_LINES && output.chars().count() <= OUTPUT_CHARS {
            self.say_preformatted(output);
            return;
        }
        self.send(Outgoing::Document {
            name: format!("{name}-output.txt"),
            contents: output.to_owned(),
            caption: format!("{name} output"),
        });
    }

    pub fn usage(&self, tokens: u64, context: String, cost: Option<String>) {
        self.send(Outgoing::Usage(live::Usage {
            tokens,
            context,
            cost,
        }));
    }

    pub fn ask(&mut self, question: &Question) {
        self.asked += 1;
        self.pending = Some(self.asked);
        let (html, rest) = question_html(question);
        self.question.clone_from(&html);
        let keyboard = approval_buttons(self.asked, question.always);
        let key = format!("{APPROVAL}{}", self.asked);
        self.send(Outgoing::Buttons {
            key,
            html,
            keyboard,
        });
        if let (Some(rest), Some(preview)) = (rest, &question.preview) {
            self.send(Outgoing::Document {
                name: question.file_name.clone(),
                contents: preview.clone(),
                caption: rest,
            });
        }
    }

    /// Tells the chat how the waiting question was answered; `button` is the phone's press.
    pub fn settle(&mut self, answer: &Answer, button: Option<String>) {
        let Some(approval) = self.pending.take() else {
            return;
        };
        let word = match answer {
            Answer::Yes => "✓ yes",
            Answer::Always | Answer::AlwaysInProject => "✓ always",
            Answer::No { .. } => "✗ no",
        };
        let place = if button.is_some() {
            "from the phone"
        } else {
            "in the terminal"
        };
        let outcome = format!("{word}, {place}");
        self.settle_question(approval, &outcome, button);
    }

    fn settle_question(&mut self, approval: u64, outcome: &str, button: Option<String>) {
        let html = format!("{}\n<i>{}</i>", self.question, text::escape(outcome));
        let button = button.map(|query| (query, outcome.to_owned()));
        let key = format!("{APPROVAL}{approval}");
        self.send(Outgoing::Settled { key, html, button });
    }

    /// A message with buttons to pick one of `values`, each shown as its label.
    pub fn picker(&self, list: &str, html: String, values: &[(String, String)]) {
        let keyboard = pick_buttons(list, values);
        let key = list.to_owned();
        self.send(Outgoing::Buttons {
            key,
            html,
            keyboard,
        });
    }

    /// Puts what was picked in place of the list; `query` is the press to answer.
    pub fn picked(&self, list: &str, text: &str, query: Option<String>) {
        let button = query.map(|query| (query, text.to_owned()));
        let html = text::escape(text);
        let key = list.to_owned();
        self.send(Outgoing::Settled { key, html, button });
    }

    /// Ends the turn: the status folds into a summary, the answer goes out whole, and the
    /// question left open says the turn ended.
    pub fn turn_end(&mut self, problem: Option<&str>) {
        if let Some(approval) = self.pending.take() {
            self.settle_question(approval, "the turn ended", None);
        }
        self.send(Outgoing::TurnEnd(problem.map(str::to_owned)));
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Six digits from the process's random hash keys and the clock.
fn pairing_code() -> String {
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    hasher.write_u128(nanos);
    format!("{:06}", hasher.finish() % 1_000_000)
}

#[cfg(test)]
mod fake_telegram;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod turn_tests;
