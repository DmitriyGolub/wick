//! Commands and buttons from the paired Telegram chat: `/stop`, `/status`, `/mode`, `/model`,
//! `/new`, `/undo`, `/unpair` and `/help`; lists come as buttons, and a question can be
//! answered on either side, the first answer wins.

use std::fmt::Write;

use wick_agent::bus::Answer;

use super::Interface;
use crate::remote::{Choice, Press};

pub const HELP: &str = "Text me a task and wick starts it, or queues it while a turn runs (🫡). 👀 means it started, 👍 done, 👎 failed or stopped.
/stop stops the turn (Esc)
/status shows model, mode and what runs
/mode and /model switch them with buttons
/new starts a new conversation, /undo takes back the last turn
/unpair forgets this chat
Questions come with Yes, Always and No buttons.";
const PHONE_MODES: [&str; 3] = ["ask", "auto-edit", "plan"];
const MODELS_SHOWN: usize = 24;
const MODEL_LABEL_CHARS: usize = 30;
const STOP_SEEN: &str = "👌";

pub fn command(interface: &mut Interface, name: &str, argument: &str, message: i64) {
    match name {
        "/stop" if interface.turn.started.is_some() => {
            interface.interrupt();
            interface.say("stopped from the phone");
            interface.tell_phone(|remote| remote.react(message, STOP_SEEN));
        }
        "/stop" => interface.reply("nothing runs"),
        "/status" => {
            let status = status(interface);
            interface.tell_phone(|remote| remote.say_preformatted(&status));
        }
        "/mode" if argument.is_empty() => mode_picker(interface),
        "/mode" => switch_mode(interface, argument, None),
        "/model" => model_list(interface),
        "/new" => new_conversation(interface),
        "/undo" => undo(interface),
        "/unpair" => super::remote::unpair(interface),
        "/start" | "/help" => interface.reply(HELP),
        _ => interface.reply("unknown command; /help lists them"),
    }
}

pub fn button(interface: &mut Interface, press: Press, query: String) {
    match press {
        Press::Approval { approval, choice } => approve(interface, approval, choice, query),
        Press::Pick { list, value } => match list.as_str() {
            "mode" => switch_mode(interface, &value, Some(query)),
            "model" => switch_model(interface, &value, query),
            "undo" => confirm_undo(interface, value == "yes", query),
            _ => interface.tell_phone(|remote| remote.answer_button(query, "this list is gone")),
        },
    }
}

fn approve(interface: &mut Interface, approval: u64, choice: Choice, query: String) {
    let waiting = interface
        .services
        .remote
        .as_ref()
        .and_then(|remote| remote.pending);
    if interface.approval.is_none() || waiting != Some(approval) {
        interface.tell_phone(|remote| remote.answer_button(query, "already answered"));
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

fn mode_picker(interface: &mut Interface) {
    let current = interface.modes.current.clone();
    let values: Vec<(String, String)> = PHONE_MODES
        .iter()
        .map(|mode| {
            let label = if *mode == current {
                format!("• {mode}")
            } else {
                (*mode).to_owned()
            };
            ((*mode).to_owned(), label)
        })
        .collect();
    let html = format!("mode: <b>{current}</b>; pick another");
    interface.tell_phone(|remote| remote.picker("mode", html, &values));
}

fn switch_mode(interface: &mut Interface, wanted: &str, query: Option<String>) {
    let outcome = if !PHONE_MODES.contains(&wanted) {
        "the phone can switch to ask, auto-edit or plan".to_owned()
    } else if interface.session.is_none() {
        "wait for the turn to end".to_owned()
    } else {
        interface.set_mode(wanted.to_owned());
        format!("mode is now {}", interface.modes.current)
    };
    match query {
        Some(query) => interface.tell_phone(|remote| remote.picked("mode", &outcome, Some(query))),
        None => interface.reply(&outcome),
    }
}

fn model_list(interface: &mut Interface) {
    if interface.session.is_none() {
        interface.reply("wait for the turn to end");
        return;
    }
    interface.tell_phone(|remote| remote.wants_models = true);
    super::models::ask_for_phone(interface);
}

/// Shows the providers' models as buttons when the phone asked for them; `false` when it did
/// not, so the list goes under the input as usual.
pub fn models_listed(interface: &mut Interface, names: Vec<String>) -> bool {
    let current = interface.model.name.clone();
    let Some(remote) = interface.services.remote.as_mut() else {
        return false;
    };
    if !std::mem::take(&mut remote.wants_models) {
        return false;
    }
    if names.is_empty() {
        remote.say("no provider answered; wick login PROVIDER adds a key");
        return true;
    }
    let values: Vec<(String, String)> = names
        .iter()
        .take(MODELS_SHOWN)
        .enumerate()
        .map(|(index, name)| {
            let short = name.rsplit('/').next().unwrap_or(name);
            let label = crate::remote::cut(short, MODEL_LABEL_CHARS);
            let label = if *short == current {
                format!("• {label}")
            } else {
                label
            };
            (index.to_string(), label)
        })
        .collect();
    let more = names.len().saturating_sub(MODELS_SHOWN);
    let mut html = format!(
        "model: <b>{}</b>; pick another",
        crate::remote::escape(&current)
    );
    if more > 0 {
        let _ = write!(
            html,
            "\n<i>{more} more: /model in the terminal lists them all</i>"
        );
    }
    remote.models = names;
    remote.picker("model", html, &values);
    true
}

fn switch_model(interface: &mut Interface, value: &str, query: String) {
    let name = interface.services.remote.as_ref().and_then(|remote| {
        let index: usize = value.parse().ok()?;
        remote.models.get(index).cloned()
    });
    let outcome = match name {
        None => "this list is gone; send /model again".to_owned(),
        Some(_) if interface.session.is_none() => "wait for the turn to end".to_owned(),
        Some(name) => {
            super::models::switch(interface, &name);
            format!("model is now {}", interface.model.name)
        }
    };
    interface.tell_phone(|remote| remote.picked("model", &outcome, Some(query)));
}

fn new_conversation(interface: &mut Interface) {
    if interface.session.is_none() {
        interface.reply("wait for the turn to end");
        return;
    }
    super::sessions::new_conversation(interface);
    interface.finished.push(String::new());
    interface.reply("new conversation; the earlier one is in /resume in the terminal");
}

fn undo(interface: &mut Interface) {
    if interface.session.is_none() {
        interface.reply("wait for the turn to end");
        return;
    }
    let Some(text) = super::undo::phone_question(interface) else {
        interface.reply("nothing to undo in this conversation");
        return;
    };
    super::undo::propose(interface, Some("1"));
    if interface.confirm.is_none() {
        return;
    }
    let values = [
        ("yes".to_owned(), "Undo".to_owned()),
        ("no".to_owned(), "Keep".to_owned()),
    ];
    let html = crate::remote::escape(&text);
    interface.tell_phone(|remote| remote.picker("undo", html, &values));
}

fn confirm_undo(interface: &mut Interface, accepted: bool, query: String) {
    if interface.confirm.is_none() {
        interface.tell_phone(|remote| remote.picked("undo", "already answered", Some(query)));
        return;
    }
    super::undo::confirm(interface, accepted);
    let outcome = if accepted { "undone" } else { "left as it was" };
    interface.tell_phone(|remote| remote.picked("undo", outcome, Some(query)));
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
    let cost = interface
        .meter
        .spend
        .label()
        .unwrap_or_else(|| "unknown".to_owned());
    format!(
        "folder  {}\nmodel   {}\nmode    {}\nnow     {doing}\nqueued  {}\ncontext {context}\ncost    {cost}",
        super::remote::folder(interface),
        interface.model.name,
        interface.modes.current,
        interface.queued.len()
    )
}
