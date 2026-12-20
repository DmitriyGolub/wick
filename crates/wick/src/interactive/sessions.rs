//! `/new`, `/resume`: starting over and going back to an earlier conversation.

use super::Interface;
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
    interface.shell_notes.clear();
    interface.say("new conversation");
    interface.finished.push(String::new());
}

pub fn resume(interface: &mut Interface, wanted: Option<&str>) {
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let root = session.agent.root.clone();
    let Some(wanted) = wanted else {
        list_sessions(interface);
        return;
    };
    let folder = Paths::detect().project_sessions(&root);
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
    match sessions::resume(&mut session.agent, &saved) {
        Ok(()) => {
            session.load_checkpoints();
            interface.meter.usage = wick_wire::Usage::default();
            interface.meter.spend = crate::pricing::Spend::default();
            interface.replay();
        }
        Err(error) => interface.say(&format!("cannot open {}: {error}", saved.path.display())),
    }
}

pub fn list_sessions(interface: &mut Interface) {
    let Some(root) = interface
        .session
        .as_ref()
        .map(|session| session.agent.root.clone())
    else {
        return;
    };
    let saved = sessions::list(&Paths::detect().project_sessions(&root));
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
