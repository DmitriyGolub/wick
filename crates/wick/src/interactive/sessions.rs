//! `/new`, `/resume`, `/fork`: starting over, going back to an earlier conversation, and
//! branching off this one.

use super::Interface;
use super::completion::Choice;
use crate::paths::Paths;
use wick_agent::session::{self as sessions, LISTED};

/// How many ids a fork tries before it gives up on finding a free one.
const FORK_TRIES: usize = 100;

pub fn new_conversation(interface: &mut Interface) {
    start_over(interface);
    interface.say("new conversation");
}

/// Forgets the conversation, its checkpoints and what it cost.
fn start_over(interface: &mut Interface) {
    if let Some(session) = interface.session.as_mut() {
        crate::setup::restart(&mut session.agent);
        session.checkpoints.clear();
    }
    interface.meter.usage = wick_wire::Usage::default();
    interface.meter.spend = crate::pricing::Spend::default();
    interface.meter.context = 0;
    interface.meter.last_prompt = 0;
    interface.meter.requests.count = 0;
    interface.meter.requests.prompt_tokens = 0;
    interface.shell_notes.clear();
    super::plan_view::forget(interface);
}

/// `/clear`: a new conversation on an empty screen that starts with the start screen again,
/// as a fresh `wick` would.
pub fn clear(interface: &mut Interface) {
    start_over(interface);
    interface.finished.clear();
    interface.screen.wipe();
    let model = interface.session.as_ref().map(|session| {
        let target = &session.agent.target;
        format!("{}/{}", target.endpoint.provider, target.model)
    });
    interface
        .finished
        .extend(crate::welcome::lines(true, model.as_deref()));
    interface.blank_line();
    interface.echo_again();
    interface.say("new conversation");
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
        let count = sessions::list(&folder).len();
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
            interface.meter.last_prompt = 0;
            interface.replay();
        }
        Err(error) => interface.say(&format!("cannot open {}: {error}", saved.path.display())),
    }
}

/// The list under the input after `/resume `: earlier conversations by number, newest first,
/// found by any of their prompts.
pub fn open_list(interface: &mut Interface) {
    let saved = sessions::list(&Paths::detect().project_sessions(&interface.root));
    let mut choices: Vec<Choice> = saved
        .iter()
        .enumerate()
        .map(|(index, session)| {
            let when = session.modified.map_or_else(String::new, crate::clock::ago);
            Choice {
                name: (index + 1).to_string(),
                hint: format!(
                    "{when} · {} · {}",
                    session.title,
                    crate::text::counted(session.messages, "message")
                ),
            }
        })
        .collect();
    let searched = saved.into_iter().map(|session| session.prompts).collect();
    if choices.is_empty() {
        choices.push(Choice::note("no earlier conversations in this folder"));
    } else {
        choices.push(Choice::note(
            "type to search every prompt · Ctrl+X deletes the picked one",
        ));
    }
    interface.open_searched("/resume", choices, searched);
}

/// Ctrl+X on a row of the `/resume` list: asks before the conversation is deleted.
pub fn propose_delete(interface: &mut Interface, wanted: &str) {
    let Some(saved) = sessions::find(&Paths::detect().project_sessions(&interface.root), wanted)
    else {
        return;
    };
    let current = interface
        .session
        .as_ref()
        .and_then(|session| session.agent.session.as_ref())
        .is_some_and(|log| log.path == saved.path);
    if current {
        interface.say("this is the conversation in use; /new first to delete it");
        return;
    }
    interface.say(&format!(
        "delete “{}”, {}?",
        saved.title,
        crate::text::counted(saved.messages, "message")
    ));
    interface.confirm = Some(super::undo::Confirm::Delete(saved));
}

/// Deletes the conversation `propose_delete` asked about, and shows the list again.
pub fn delete(interface: &mut Interface, saved: &sessions::Saved, accepted: bool) {
    if !accepted {
        interface.say("kept");
    } else if let Err(error) = sessions::delete(&saved.path) {
        interface.say(&format!("cannot delete {}: {error}", saved.path.display()));
    } else {
        interface.say(&format!("deleted “{}”", saved.title));
    }
    if interface.editor.text().starts_with("/resume") {
        open_list(interface);
    }
}

/// `/fork [NAME]`: this conversation continues in a copy, the original stays in `/resume`.
pub fn fork(interface: &mut Interface, name: Option<&str>) {
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some(path) = session
        .agent
        .session
        .as_ref()
        .filter(|log| log.is_saved())
        .map(|log| log.path.clone())
    else {
        interface.say("nothing to fork yet: say something first");
        return;
    };
    let name = name
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(
            || format!("fork of {}", current_title(&path)),
            str::to_owned,
        );
    let forked = sessions::fork(&path, &fork_id(&path), &name)
        .and_then(|copy| sessions::SessionLog::open(&copy));
    match forked {
        Ok(log) => {
            session.agent.session = Some(log);
            session.save_checkpoints();
            interface.say(&format!("now in “{name}” · the original stays in /resume"));
        }
        Err(error) => interface.say(&format!("cannot fork: {error}")),
    }
}

fn current_title(path: &std::path::Path) -> String {
    let folder = path.parent().unwrap_or(path);
    let id = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned());
    sessions::list(folder)
        .into_iter()
        .find(|saved| Some(&saved.id) == id.as_ref())
        .map_or_else(|| "this conversation".to_owned(), |saved| saved.title)
}

/// A new session id beside `path` that no file has yet.
fn fork_id(path: &std::path::Path) -> String {
    let base = crate::clock::session_id();
    let folder = path.parent().unwrap_or(path);
    (1..=FORK_TRIES)
        .map(|number| {
            if number == 1 {
                base.clone()
            } else {
                format!("{base}-{number}")
            }
        })
        .find(|id| !folder.join(format!("{id}.jsonl")).exists())
        .unwrap_or(base)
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
            "{:>2}  {when:<12}{}  · {}",
            index + 1,
            session.title,
            crate::text::counted(session.messages, "message")
        ));
    }
    interface.say("/resume N continues one");
    interface.finished.push(String::new());
}
