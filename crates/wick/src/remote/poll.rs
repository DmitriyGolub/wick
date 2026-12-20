//! The thread that reads the bot's updates by long polling. Only the paired private chat gets
//! through; until a chat is paired, only `/pair CODE` is read.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::outbox::Outgoing;
use super::telegram::{Telegram, TelegramError};
use super::{Choice, Incoming};

/// A pairing code works this long and for this many wrong tries.
pub const PAIRING_TIME: Duration = Duration::from_secs(600);
const PAIRING_TRIES: u32 = 5;
const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(30);
const STOP_CHECK: Duration = Duration::from_millis(100);

/// What the poller hands to the interface; `false` back means nobody listens any more.
pub type Deliver = Box<dyn Fn(Incoming) -> bool + Send>;

pub struct Poller {
    pub telegram: Telegram,
    pub chat: Option<i64>,
    pub code: Option<String>,
    pub wait_seconds: u64,
    pub stop: Arc<AtomicBool>,
    pub outbox: Sender<Outgoing>,
    pub deliver: Deliver,
}

/// One update from a private chat.
#[derive(Debug, PartialEq, Eq)]
enum Update {
    Text {
        chat: i64,
        text: String,
    },
    Button {
        chat: i64,
        query: String,
        data: String,
    },
}

struct Pairing {
    opened: Instant,
    wrong: u32,
}

impl Poller {
    pub fn spawn(self) {
        std::thread::spawn(move || self.run());
    }

    fn run(mut self) {
        match self.telegram.bot_name() {
            Ok(bot) => self.hand(Incoming::Started { bot }),
            Err(error) => {
                self.hand(Incoming::Failed(error.message));
                return;
            }
        }
        let mut pairing = Pairing {
            opened: Instant::now(),
            wrong: 0,
        };
        let mut offset = None;
        let mut retry = FIRST_RETRY;
        let mut troubled = false;
        while !self.stopped() {
            match self.next_batch(&mut offset) {
                Ok(updates) => {
                    if std::mem::take(&mut troubled) {
                        self.hand(Incoming::Notice("Telegram answers again".into()));
                    }
                    retry = FIRST_RETRY;
                    for update in updates.iter().filter_map(parse) {
                        if self.stopped() {
                            return;
                        }
                        self.handle(update, &mut pairing);
                    }
                }
                Err(error) if error.fatal => {
                    self.hand(Incoming::Failed(error.message));
                    return;
                }
                Err(error) => {
                    if !std::mem::replace(&mut troubled, true) {
                        self.hand(Incoming::Notice(format!("{}; retrying", error.message)));
                    }
                    self.pause(retry);
                    retry = (retry * 2).min(LAST_RETRY);
                }
            }
        }
    }

    /// The next updates; the first call only skips what was sent while wick was not
    /// listening, so an old message never starts a turn.
    fn next_batch(&self, offset: &mut Option<i64>) -> Result<Vec<Value>, TelegramError> {
        let Some(current) = *offset else {
            let backlog = self.telegram.updates(-1, 0)?;
            *offset = Some(
                backlog
                    .iter()
                    .map(update_id)
                    .max()
                    .map_or(0, |last| last + 1),
            );
            return Ok(Vec::new());
        };
        let updates = self.telegram.updates(current, self.wait_seconds)?;
        if let Some(last) = updates.iter().map(update_id).max() {
            *offset = Some(last + 1);
        }
        Ok(updates)
    }

    fn handle(&mut self, update: Update, pairing: &mut Pairing) {
        let chat = match &update {
            Update::Text { chat, .. } | Update::Button { chat, .. } => *chat,
        };
        match (self.chat, update) {
            (Some(allowed), update) if allowed == chat => self.dispatch(update),
            (None, Update::Text { chat, text }) => self.pair(chat, &text, pairing),
            _ => {}
        }
    }

    fn dispatch(&self, update: Update) {
        match update {
            Update::Text { chat, text } => match command(&text) {
                Some((name, _)) if name == "/pair" => {
                    self.tell(chat, "this chat is already paired");
                }
                Some((name, argument)) => self.hand(Incoming::Command { name, argument }),
                None => self.hand(Incoming::Prompt(text)),
            },
            Update::Button { query, data, .. } => {
                if let Some((approval, choice)) = button(&data) {
                    self.hand(Incoming::Button {
                        approval,
                        choice,
                        query,
                    });
                } else {
                    let text = "this button is not wick's".to_owned();
                    let _ = self.outbox.send(Outgoing::Button { query, text });
                }
            }
        }
    }

    fn pair(&mut self, chat: i64, text: &str, pairing: &mut Pairing) {
        let Some(code) = self.code.clone() else {
            return;
        };
        if pairing.opened.elapsed() > PAIRING_TIME {
            self.code = None;
            self.hand(Incoming::PairingClosed("the pairing code expired".into()));
            return;
        }
        match command(text) {
            Some((name, offered)) if name == "/pair" && offered == code => {
                self.chat = Some(chat);
                self.code = None;
                let _ = self.outbox.send(Outgoing::Chat(chat));
                self.hand(Incoming::Paired { chat });
            }
            Some((name, _)) if name == "/pair" => {
                pairing.wrong += 1;
                if pairing.wrong >= PAIRING_TRIES {
                    self.code = None;
                    self.tell(chat, "too many wrong codes; pairing is closed");
                    self.hand(Incoming::PairingClosed(
                        "too many wrong pairing codes".into(),
                    ));
                } else {
                    self.tell(chat, "wrong code");
                }
            }
            _ => self.tell(chat, "send /pair and the 6-digit code that wick shows"),
        }
    }

    fn tell(&self, chat: i64, text: &str) {
        let text = text.to_owned();
        let _ = self.outbox.send(Outgoing::Reply { chat, text });
    }

    fn hand(&self, incoming: Incoming) {
        if !(self.deliver)(incoming) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn pause(&self, length: Duration) {
        let until = Instant::now() + length;
        while Instant::now() < until && !self.stopped() {
            std::thread::sleep(STOP_CHECK);
        }
    }
}

fn update_id(update: &Value) -> i64 {
    update["update_id"].as_i64().unwrap_or_default()
}

/// A text message or a button press from a private chat; groups never count.
fn parse(update: &Value) -> Option<Update> {
    let private = |chat: &Value| chat["type"] == "private";
    if let Some(query) = update.get("callback_query") {
        let chat = &query["message"]["chat"];
        return private(chat).then(|| Update::Button {
            chat: chat["id"].as_i64().unwrap_or_default(),
            query: query["id"].as_str().unwrap_or_default().to_owned(),
            data: query["data"].as_str().unwrap_or_default().to_owned(),
        });
    }
    let message = update.get("message")?;
    let chat = &message["chat"];
    let text = message["text"].as_str()?;
    private(chat).then(|| Update::Text {
        chat: chat["id"].as_i64().unwrap_or_default(),
        text: text.to_owned(),
    })
}

/// `/mode@wick_bot plan` as `("/mode", "plan")`; `None` for text that is not a command.
fn command(text: &str) -> Option<(String, String)> {
    let text = text.trim();
    if !text.starts_with('/') {
        return None;
    }
    let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let name = word.split('@').next().unwrap_or(word).to_lowercase();
    Some((name, rest.trim().to_owned()))
}

/// `a:7:y` as question 7 and its choice.
fn button(data: &str) -> Option<(u64, Choice)> {
    let mut parts = data.split(':');
    if parts.next() != Some("a") {
        return None;
    }
    let approval = parts.next()?.parse().ok()?;
    let choice = match parts.next()? {
        "y" => Choice::Yes,
        "a" => Choice::Always,
        "n" => Choice::No,
        _ => return None,
    };
    Some((approval, choice))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_commands_and_buttons() {
        assert_eq!(
            command("/mode@wick_bot  plan"),
            Some(("/mode".into(), "plan".into()))
        );
        assert_eq!(command("/STOP"), Some(("/stop".into(), String::new())));
        assert_eq!(command("fix the tests"), None);
        assert_eq!(button("a:7:y"), Some((7, Choice::Yes)));
        assert_eq!(button("a:7:x"), None);
        assert_eq!(button("other"), None);
    }

    #[test]
    fn group_messages_do_not_count() {
        let group =
            json!({"update_id": 1, "message": {"chat": {"id": -5, "type": "group"}, "text": "hi"}});
        assert_eq!(parse(&group), None);
        let private = json!({"update_id": 2, "message": {"chat": {"id": 5, "type": "private"}, "text": "hi"}});
        assert_eq!(
            parse(&private),
            Some(Update::Text {
                chat: 5,
                text: "hi".into()
            })
        );
    }
}
