//! `/remote`: the conversation reached from a phone through a Telegram bot. Text from the paired
//! chat becomes a prompt, `/stop`, `/status` and `/mode` work as in the terminal, and questions
//! can be answered on either side; the first answer wins.

use wick_agent::bus::Answer;

use super::Interface;
use super::host::Message;
use crate::auth;
use crate::remote::{Choice, Incoming, PAIRING_TIME, POLL_SECONDS, Remote, Settings};

const PHONE_MODES: [&str; 3] = ["ask", "auto-edit", "plan"];
const PHONE_HELP: &str = "Text me a task and wick starts it, or queues it while a turn runs.
/stop stops the turn (Esc)
/status shows model, mode and what runs
/mode [ask|auto-edit|plan] shows or switches the mode
Questions come with Yes, Always and No buttons.";

/// `/remote`, `/remote on` or `/remote off`.
pub fn command(interface: &mut Interface, argument: Option<&str>) {
    match argument {
        None | Some("on") => start(interface),
        Some("off") => stop(interface),
        Some(other) => interface.say(&format!(
            "unknown /remote {other}; /remote starts it, /remote off stops it"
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
            remote.say("wick stopped remote control");
            interface.say("remote off");
        }
        None => interface.say("remote is off; /remote starts it"),
    }
}

/// Says goodbye in the chat when wick quits.
pub fn close(interface: &mut Interface) {
    if let Some(remote) = interface.services.remote.take() {
        remote.close("wick quit");
    }
}

/// `remote: telegram @bot` for the footer while remote control is on.
pub fn footer_text(interface: &Interface) -> Option<String> {
    let remote = interface.services.remote.as_ref()?;
    let bot = remote.bot.as_deref().unwrap_or("…");
    Some(match &remote.code {
        Some(code) => format!("remote: telegram {bot} · /pair {code}"),
        None => format!("remote: telegram {bot}"),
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
        Incoming::Prompt(text) => prompt(interface, &text),
        Incoming::Command { name, argument } => phone_command(interface, &name, &argument),
        Incoming::Button {
            approval,
            choice,
            query,
        } => button(interface, approval, choice, query),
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
        None => interface.say(&format!("remote: telegram {bot}, paired chat")),
    }
}

fn paired(interface: &mut Interface, chat: i64) {
    let folder = folder(interface);
    interface.tell_phone(|remote| {
        remote.paired(chat);
        remote.say(&format!(
            "paired: this chat now drives wick in {folder}\n\n{PHONE_HELP}"
        ));
    });
    if let Err(error) = auth::save(auth::TELEGRAM_CHAT, &chat.to_string()) {
        interface.say(&format!("remote: paired, but not saved: {error}"));
    }
    interface.say("remote: paired with a Telegram chat");
}

fn prompt(interface: &mut Interface, text: &str) {
    if interface.session.is_none() || interface.confirm.is_some() {
        interface.queued.push(text.to_owned());
        interface.reply("queued; it starts when the turn ends");
        return;
    }
    interface.start(text);
}

fn phone_command(interface: &mut Interface, name: &str, argument: &str) {
    match name {
        "/stop" if interface.turn.started.is_some() => {
            interface.interrupt();
            interface.say("stopped from the phone");
            interface.reply("stopping");
        }
        "/stop" => interface.reply("nothing runs"),
        "/status" => {
            let status = status(interface);
            interface.reply(&status);
        }
        "/mode" => mode(interface, argument),
        "/start" | "/help" => interface.reply(PHONE_HELP),
        _ => interface.reply("unknown command; /help lists them"),
    }
}

fn mode(interface: &mut Interface, wanted: &str) {
    if wanted.is_empty() {
        let text = format!(
            "mode: {} · /mode ask, auto-edit or plan",
            interface.modes.current
        );
        interface.reply(&text);
        return;
    }
    if !PHONE_MODES.contains(&wanted) {
        interface.reply("the phone can switch to ask, auto-edit or plan");
        return;
    }
    if interface.session.is_none() {
        interface.reply("wait for the turn to end");
        return;
    }
    if wanted == "plan" && interface.modes.current != "plan" {
        interface
            .modes
            .current
            .clone_into(&mut interface.modes.before_plan);
    }
    interface.set_mode(wanted.to_owned());
    let text = format!("mode is now {}", interface.modes.current);
    interface.reply(&text);
}

fn button(interface: &mut Interface, approval: u64, choice: Choice, query: String) {
    let waiting = interface
        .services
        .remote
        .as_ref()
        .and_then(|remote| remote.pending);
    if interface.approval.is_none() || waiting != Some(approval) {
        if let Some(remote) = &interface.services.remote {
            remote.answer_button(query, "already answered");
        }
        return;
    }
    let (answer, word) = match choice {
        Choice::Yes => (Answer::Yes, "yes"),
        Choice::Always => (Answer::Always, "always"),
        Choice::No => (
            Answer::No {
                reason: String::new(),
            },
            "no",
        ),
    };
    interface.say(&format!("answered from the phone: {word}"));
    interface.answer_from(answer, Some(query));
}

fn status(interface: &Interface) -> String {
    let doing = if interface.approval.is_some() {
        "waiting for an answer".to_owned()
    } else if let Some((tool, _)) = &interface.turn.running_tool {
        format!("running {tool}")
    } else if interface.turn.started.is_some() {
        "working".to_owned()
    } else {
        "idle".to_owned()
    };
    let context = interface.meter.context_label(interface.model.window);
    format!(
        "folder  {}\nmodel   {}\nmode    {}\nnow     {doing}\nqueued  {}\ncontext {context}",
        folder(interface),
        interface.model.name,
        interface.modes.current,
        interface.queued.len()
    )
}

fn folder(interface: &Interface) -> String {
    interface
        .session
        .as_ref()
        .map(|session| session.agent.root.display().to_string())
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|path| path.display().to_string())
        })
        .unwrap_or_default()
}

impl Interface {
    /// Runs `action` on the remote when it is on.
    pub(super) fn tell_phone(&mut self, action: impl FnOnce(&mut Remote)) {
        if let Some(remote) = self.services.remote.as_mut() {
            action(remote);
        }
    }

    fn reply(&mut self, text: &str) {
        self.tell_phone(|remote| remote.say(text));
    }
}
