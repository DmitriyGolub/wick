//! `/new`, `/resume`: starting over and going back to an earlier conversation.

use super::Interface;
use super::completion::Choice;
use super::state::Arguments;
use crate::paths::Paths;
use wick_agent::session::{self as sessions, LISTED};

pub fn new_conversation(interface: &mut Interface) {
    if let Some(session) = interface.session.as_mut() {
        crate::setup::restart(&mut session.agent);
        session.checkpoints.clear();
    }
    interface.meter.usage = wick_wire::Usage::default();
    interface.meter.spend = crate::pricing::Spend::default();
    interface.meter.context = 0;
    interface.meter.estimated_tokens = 0;
    interface.shell_notes.clear();
    interface.say("new conversation");
    interface.finished.push(String::new());
}

/// `/clear`: a new conversation on an empty screen that starts with the start screen again,
/// as a fresh `wick` would.
pub fn clear(interface: &mut Interface) {
    new_conversation(interface);
    interface.finished.clear();
    interface.screen.wipe();
    let model = interface.session.as_ref().map(|session| {
        let target = &session.agent.target;
        format!("{}/{}", target.endpoint.provider, target.model)
    });
    interface
        .finished
        .extend(crate::welcome::lines(true, model.as_deref()));
}

pub fn resume(interface: &mut Interface, wanted: Option<&str>) {
    let Some(wanted) = wanted else {
        interface.editor.insert("/resume ");
        open_list(interface);
        return;
    };
    interface.completion.arguments = None;
    let folder = Paths::detect().project_sessions(&interface.root);
    let Some(saved) = sessions::find(&folder, wanted) else {
        let count = sessions::list(&folder).len().min(LISTED);
        let text = if wanted.parse::<usize>().is_ok() {
            format!("no conversation number {wanted}: the list has {count}; /resume lists them")
        } else {
            format!(
                "no conversation {wanted}; give a number from /resume or at least {} characters of an id",
                sessions::ID_PREFIX_MIN
            )
        };
        interface.say(&text);
        return;
    };
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    match sessions::resume(&mut session.agent, &saved) {
        Ok(()) => {
            session.load_checkpoints();
            interface.meter.usage = wick_wire::Usage::default();
            interface.meter.spend = crate::pricing::Spend::default();
            interface.meter.estimated_tokens = 0;
            interface.replay();
        }
        Err(error) => interface.say(&format!("cannot open {}: {error}", saved.path.display())),
    }
}

/// The list under the input after `/resume `: earlier conversations by number, newest first.
pub fn open_list(interface: &mut Interface) {
    let saved = sessions::list(&Paths::detect().project_sessions(&interface.root));
    let mut choices: Vec<Choice> = saved
        .iter()
        .take(LISTED)
        .enumerate()
        .map(|(index, session)| {
            let when = session.modified.map_or_else(String::new, crate::clock::ago);
            Choice {
                name: (index + 1).to_string(),
                hint: format!("{when} · {} · {} messages", session.title, session.messages),
            }
        })
        .collect();
    if choices.is_empty() {
        choices.push(Choice {
            name: String::new(),
            hint: "no earlier conversations in this folder".into(),
        });
    }
    interface.completion.index = 0;
    interface.completion.arguments = Some(Arguments {
        command: "/resume",
        choices,
    });
}

pub fn list_sessions(interface: &mut Interface) {
    let saved = sessions::list(&Paths::detect().project_sessions(&interface.root));
    if saved.is_empty() {
        interface.say("no earlier conversations in this folder");
        return;
    }
    for (index, session) in saved.iter().take(LISTED).enumerate() {
        let when = session.modified.map_or_else(String::new, crate::clock::ago);
        interface.say(&format!(
            "{:>2}  {when:<12}{}  · {} messages",
            index + 1,
            session.title,
            session.messages
        ));
    }
    interface.say("/resume N continues one");
    interface.finished.push(String::new());
}
