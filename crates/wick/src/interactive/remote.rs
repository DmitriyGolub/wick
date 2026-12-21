//! `/remote`: the conversation reached from a phone through a Telegram bot. The paired chat is
//! saved, so `/remote` later, here or in another folder, reconnects to it without a new code;
//! `/remote unpair` or `/unpair` in the chat forgets it.

use super::Interface;
use super::host::Message;
use super::preview::{Body, Preview};
use crate::auth;
use crate::diff::{Kind, Row};
use crate::remote::{Incoming, PAIRING_TIME, POLL_SECONDS, Question, Remote, Settings};

/// `/remote`, `/remote on`, `/remote off` or `/remote unpair`.
pub fn command(interface: &mut Interface, argument: Option<&str>) {
    match argument {
        None | Some("on") => start(interface),
        Some("off") => stop(interface),
        Some("unpair") => unpair(interface),
        Some(other) => interface.say(&format!(
            "unknown /remote {other}; /remote starts it, /remote off stops it, /remote unpair forgets the chat"
        )),
    }
}

pub fn start(interface: &mut Interface) {
    if interface.services.remote.is_some() {
        let state = footer_text(interface).unwrap_or_default();
        interface.say(&format!("{state} · /remote off stops it"));
        return;
    }
    let Some(token) = auth::key(auth::TELEGRAM) else {
        interface.say(
            "no bot token: make a bot with @BotFather in Telegram, then run wick login telegram",
        );
        return;
    };
    let config = crate::config::load_or_default();
    let settings = Settings {
        api: config.remote.api_url,
        token,
        chat: auth::key(auth::TELEGRAM_CHAT).and_then(|chat| chat.parse().ok()),
        full_output: config.remote.full_output,
        wait_seconds: POLL_SECONDS,
    };
    let sender = interface.sender.clone();
    let remote = Remote::start(&settings, move |incoming| {
        sender.send(Message::Remote(incoming)).is_ok()
    });
    interface.services.remote = Some(remote);
    interface.say("remote: connecting to Telegram…");
}

fn stop(interface: &mut Interface) {
    match interface.services.remote.take() {
        Some(remote) => {
            remote.say("wick stopped remote control; /remote in wick connects this chat again");
            interface.say("remote off; the chat stays paired, /remote unpair forgets it");
        }
        None => interface.say("remote is off; /remote starts it"),
    }
}

/// Forgets the paired chat and stops remote control; the next `/remote` makes a new code.
pub fn unpair(interface: &mut Interface) {
    if let Some(remote) = interface.services.remote.take() {
        remote.say("unpaired: this chat no longer drives wick");
    }
    match auth::forget(auth::TELEGRAM_CHAT) {
        Ok(()) => interface.say("remote off; the chat is forgotten, /remote pairs a new one"),
        Err(error) => interface.say(&format!(
            "remote off, but the chat is not forgotten: {error}"
        )),
    }
}

/// Says goodbye in the chat when wick quits.
pub fn close(interface: &mut Interface) {
    if let Some(remote) = interface.services.remote.take() {
        remote.close("wick quit");
    }
}

/// The footer's line while remote control is on: connecting, waiting for the code, or paired.
pub fn footer_text(interface: &Interface) -> Option<String> {
    let remote = interface.services.remote.as_ref()?;
    let Some(bot) = remote.bot.as_deref() else {
        return Some("remote: connecting to Telegram…".to_owned());
    };
    Some(match &remote.code {
        Some(code) => format!("remote: send /pair {code} to {bot}"),
        None => format!("remote: {bot} · paired"),
    })
}

pub fn handle(interface: &mut Interface, incoming: Incoming) {
    if interface.services.remote.is_none() {
        return;
    }
    match incoming {
        Incoming::Started { bot } => started(interface, &bot),
        Incoming::Paired { chat } => paired(interface, chat),
        Incoming::Failed(message) | Incoming::PairingClosed(message) => {
            interface.services.remote = None;
            interface.say(&format!("remote off: {message}"));
        }
        Incoming::Notice(text) => interface.say(&format!("remote: {text}")),
        Incoming::Prompt { text, message } => prompt(interface, &text, message),
        Incoming::Command {
            name,
            argument,
            message,
        } => super::phone::command(interface, &name, &argument, message),
        Incoming::Button { press, query } => super::phone::button(interface, press, query),
    }
}

fn started(interface: &mut Interface, bot: &str) {
    let folder = folder(interface);
    let mut code = None;
    interface.tell_phone(|remote| {
        remote.bot = Some(bot.to_owned());
        code.clone_from(&remote.code);
        if code.is_none() {
            remote.say(&format!("wick is listening in {folder}"));
        }
    });
    match code {
        Some(code) => interface.say(&format!(
            "remote: send /pair {code} to {bot} in Telegram within {} minutes",
            PAIRING_TIME.as_secs() / 60
        )),
        None => interface.say(&format!(
            "remote: {bot}, the chat paired before; /remote unpair forgets it"
        )),
    }
}

fn paired(interface: &mut Interface, chat: i64) {
    let folder = folder(interface);
    interface.tell_phone(|remote| {
        remote.paired(chat);
        remote.say(&format!(
            "paired: this chat now drives wick in {folder}. It stays paired: /remote in any wick on this computer connects here again.\n\n{}",
            super::phone::HELP
        ));
    });
    if let Err(error) = auth::save(auth::TELEGRAM_CHAT, &chat.to_string()) {
        interface.say(&format!("remote: paired, but not saved: {error}"));
    }
    interface.say("remote: paired with a Telegram chat");
}

fn prompt(interface: &mut Interface, text: &str, message: i64) {
    let queued = interface.session.is_none() || interface.confirm.is_some();
    interface.tell_phone(|remote| remote.prompt_received(text, message, queued));
    if queued {
        interface.queued.push(text.to_owned());
        return;
    }
    interface.start(text);
}

pub fn folder(interface: &Interface) -> String {
    interface.root.display().to_string()
}

/// The question for the phone: the call, and the diff or the command it would run.
pub fn question(tool: &str, summary: &str, preview: &Preview) -> Question {
    let call = crate::remote::call_line(tool, summary);
    let text = match &preview.body {
        Body::Diff(rows, _) => Some(diff_text(rows)),
        Body::Whole(text) if !call.contains(text.as_str()) => Some(text.clone()),
        Body::Note(text) => Some(text.clone()),
        Body::Nothing | Body::Whole(_) => None,
    };
    let file_name = if matches!(preview.body, Body::Diff(..)) {
        format!("{tool}.diff")
    } else {
        format!("{tool}.txt")
    };
    Question {
        title: preview.question.to_owned(),
        call,
        preview: text,
        file_name,
        always: preview.always.is_some(),
    }
}

/// A diff as plain lines for a phone: `-`, `+` or a space, then the line.
fn diff_text(rows: &[Row]) -> String {
    let lines: Vec<String> = rows
        .iter()
        .map(|row| match row {
            Row::Line { kind, text, .. } => {
                let sign = match kind {
                    Kind::Context => ' ',
                    Kind::Removed => '-',
                    Kind::Added => '+',
                };
                format!("{sign}{}", text.replace('\t', "    "))
            }
            Row::Gap => "⋮".to_owned(),
        })
        .collect();
    lines.join("\n")
}

impl Interface {
    /// Runs `action` on the remote when it is on.
    pub(super) fn tell_phone(&mut self, action: impl FnOnce(&mut Remote)) {
        if let Some(remote) = self.services.remote.as_mut() {
            action(remote);
        }
    }

    pub(super) fn reply(&mut self, text: &str) {
        self.tell_phone(|remote| remote.say(text));
    }

    /// A turn starts: the phone's status message begins, and the cost so far is noted.
    pub(super) fn phone_turn_started(&mut self, prompt: &str) {
        let spent = self.meter.spend.dollars;
        self.tell_phone(|remote| {
            remote.spent_before = spent;
            remote.turn_started(prompt);
        });
    }

    /// Tokens, context and the turn's cost for the phone's status message.
    pub(super) fn phone_usage(&mut self) {
        let Some(spent_before) = self
            .services
            .remote
            .as_ref()
            .map(|remote| remote.spent_before)
        else {
            return;
        };
        let spend = crate::pricing::Spend {
            dollars: (self.meter.spend.dollars - spent_before).max(0.0),
            ..self.meter.spend
        };
        let context = self.meter.context_label(self.model.window);
        let tokens = self.turn.tokens;
        self.tell_phone(|remote| remote.usage(tokens, context, spend.label()));
    }
}
