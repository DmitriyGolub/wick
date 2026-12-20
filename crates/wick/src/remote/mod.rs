//! Remote control through a Telegram bot: one thread reads the paired chat by long polling,
//! another writes to it, and the interface talks to both through channels, so the frame loop
//! never waits for the network.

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

use outbox::Outgoing;
pub use poll::PAIRING_TIME;
use poll::Poller;
pub use telegram::API;
use telegram::Telegram;

/// How long one `getUpdates` waits for news before asking again.
pub const POLL_SECONDS: u64 = 25;
const FAREWELL_WAIT: Duration = Duration::from_secs(2);
const OUTPUT_CHARS: usize = 3000;

/// A button under a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Yes,
    Always,
    No,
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
    Prompt(String),
    Command {
        name: String,
        argument: String,
    },
    Button {
        approval: u64,
        choice: Choice,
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

/// The interface's side of a running remote: what is on, and the way to the chat.
pub struct Remote {
    pub bot: Option<String>,
    pub chat: Option<i64>,
    pub code: Option<String>,
    full_output: bool,
    outbox: Sender<Outgoing>,
    stop: Arc<AtomicBool>,
    answer: String,
    asked: u64,
    /// The question waiting on the phone's buttons.
    pub pending: Option<u64>,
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
            answer: String::new(),
            asked: 0,
            pending: None,
        }
    }

    /// Says goodbye in the chat and waits a little for it to go out, for when wick quits.
    /// Dropping the remote also sends what is queued, without waiting.
    pub fn close(self, farewell: &str) {
        self.say(farewell);
        let (done, finished) = channel();
        if self.outbox.send(Outgoing::Close(done)).is_ok() {
            let _ = finished.recv_timeout(FAREWELL_WAIT);
        }
    }

    pub fn paired(&mut self, chat: i64) {
        self.chat = Some(chat);
        self.code = None;
    }

    pub fn say(&self, text: &str) {
        let _ = self.outbox.send(Outgoing::Text(text.to_owned()));
    }

    pub fn answer_button(&self, query: String, text: &str) {
        let text = text.to_owned();
        let _ = self.outbox.send(Outgoing::Button { query, text });
    }

    /// Text the model streams; only what follows the last tool call is the answer.
    pub fn text(&mut self, delta: &str) {
        self.answer.push_str(delta);
    }

    pub fn tool_started(&mut self) {
        self.answer.clear();
    }

    pub fn tool_done(&self, name: &str, summary: &str, output: &str, is_error: bool) {
        let line = text::tool_line(name, summary, is_error);
        let _ = self.outbox.send(Outgoing::Tool(line));
        if self.full_output && !output.trim().is_empty() {
            let shown: String = output.chars().take(OUTPUT_CHARS).collect();
            let _ = self.outbox.send(Outgoing::Output(shown));
        }
    }

    pub fn ask(&mut self, tool: &str, summary: &str) {
        self.asked += 1;
        self.pending = Some(self.asked);
        let question = format!("run this?\n{}", text::call_line(tool, summary));
        let approval = self.asked;
        let _ = self.outbox.send(Outgoing::Ask { approval, question });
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
        let _ = self.outbox.send(Outgoing::Settled {
            approval,
            outcome,
            button,
        });
    }

    /// Sends the answer of the turn, or what went wrong, and closes a question left open.
    pub fn turn_end(&mut self, problem: Option<&str>) {
        if let Some(approval) = self.pending.take() {
            let outcome = "the turn ended".to_owned();
            let _ = self.outbox.send(Outgoing::Settled {
                approval,
                outcome,
                button: None,
            });
        }
        let answer = std::mem::take(&mut self.answer);
        let answer = answer.trim();
        let text = match problem {
            Some(problem) if answer.is_empty() => format!("✗ {problem}"),
            Some(problem) => format!("{answer}\n\n✗ {problem}"),
            None if answer.is_empty() => "✓ done".to_owned(),
            None => answer.to_owned(),
        };
        self.say(&text);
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
mod tests;
