//! The `/` commands.

use std::time::{Duration, Instant};

use super::Interface;
use super::host;
use crate::paths::Paths;
use crate::render;
use crate::style::Color;
use wick_agent::session::{self as sessions, LISTED};

const HELP: [&str; 13] = [
    "Enter sends · Shift+Enter or Ctrl+J new line · ↑ ↓ history · Ctrl+G opens $EDITOR",
    "Esc stops the turn · Ctrl+C clears the input, then quits",
    "/new           start a new conversation",
    "/resume [N]    list earlier conversations here, or continue number N",
    "/undo          take back the last turn: its messages and its file changes",
    "/compact       replace the conversation with a summary to free the context",
    "/model [NAME]  list the server's models, or switch to NAME or a number",
    "/status        model, mode, tokens and the session file",
    "/help          this list",
    "/quit          leave (Ctrl+D also works)",
    "",
    "wick -c continues the last conversation, wick -r ID a chosen one",
    "",
];
const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(3);

/// A question the interface asks before doing something that changes files.
pub enum Confirm {
    Undo,
}

pub fn run(interface: &mut Interface, line: &str) {
    let mut words = line.split_whitespace();
    let name = words.next().unwrap_or_default();
    let argument = words.next();
    let needs_session = ["/new", "/resume", "/undo", "/compact", "/model"];
    if needs_session.contains(&name) && interface.session.is_none() {
        interface.say("wait for the turn to end");
        return;
    }
    match name {
        "/quit" | "/exit" | "/q" => interface.quit = true,
        "/help" => HELP.iter().for_each(|line| interface.say(line)),
        "/new" => new_conversation(interface),
        "/status" => status(interface),
        "/resume" => resume(interface, argument),
        "/undo" => propose_undo(interface),
        "/compact" => compact(interface),
        "/model" => model(interface, argument),
        other => interface.say(&format!("unknown command {other}; /help lists them")),
    }
}

impl Interface {
    pub(super) fn say(&mut self, text: &str) {
        let line = format!("  {}", self.painter.paint(Color::Dim, text));
        self.finished.push(line);
    }
}

fn new_conversation(interface: &mut Interface) {
    if let Some(session) = interface.session.as_mut() {
        crate::run::restart(&mut session.agent);
        session.checkpoints.clear();
    }
    interface.usage = wick_wire::Usage::default();
    interface.context = 0;
    interface.say("new conversation");
    interface.finished.push(String::new());
}

fn status(interface: &mut Interface) {
    let session = interface
        .session
        .as_ref()
        .and_then(|session| session.agent.session.as_ref())
        .map_or_else(|| "busy".to_owned(), |log| log.path.display().to_string());
    let lines = [
        format!("model    {}", interface.model),
        format!("mode     {}", interface.mode),
        format!(
            "tokens   {} in · {} out · context {}",
            render::thousands(interface.usage.input + interface.usage.cache_read),
            render::thousands(interface.usage.output),
            render::thousands(interface.context)
        ),
        format!("session  {session}"),
        String::new(),
    ];
    for line in &lines {
        interface.say(line);
    }
}

fn resume(interface: &mut Interface, wanted: Option<&str>) {
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let root = session.agent.root.clone();
    let Some(wanted) = wanted else {
        list_sessions(interface);
        return;
    };
    let Some(saved) = sessions::find(&Paths::detect().project_sessions(&root), wanted) else {
        interface.say(&format!("no conversation {wanted}; /resume lists them"));
        return;
    };
    match sessions::resume(&mut session.agent, &saved) {
        Ok(()) => {
            session.checkpoints.clear();
            interface.usage = wick_wire::Usage::default();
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
        interface.say(&format!(
            "{:>2}  {}  {}  · {} messages",
            index + 1,
            session.id,
            session.title,
            session.messages
        ));
    }
    interface.say("/resume N continues one");
    interface.finished.push(String::new());
}

fn propose_undo(interface: &mut Interface) {
    let Some(plan) = interface
        .session
        .as_ref()
        .and_then(|session| session.checkpoints.plan())
    else {
        interface.say("nothing to undo in this conversation");
        return;
    };
    let prompt = interface.prompt_at(plan.keep).unwrap_or_default();
    interface.say(&format!("undo the turn “{}”", first_line(&prompt)));
    if !plan.saved {
        interface.say("it changed no files; only the conversation goes back");
    }
    for (status, path) in &plan.files {
        let what = match status {
            'A' => "delete, it was created",
            'D' => "bring back, it was deleted",
            _ => "restore",
        };
        interface.say(&format!("  {path}  {what}"));
    }
    interface.confirm = Some(Confirm::Undo);
}

/// Answers a pending confirmation: `true` does it.
pub fn confirm(interface: &mut Interface, accepted: bool) {
    let Some(Confirm::Undo) = interface.confirm.take() else {
        return;
    };
    if !accepted {
        interface.say("left as it was");
        return;
    }
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some(plan) = session.checkpoints.undo() else {
        interface.say("nothing to undo");
        return;
    };
    let prompt = interface.prompt_at(plan.keep);
    if let Some(session) = interface.session.as_mut() {
        session.agent.history.truncate(plan.keep);
        if let Some(log) = session.agent.session.as_mut() {
            let _ = log.rewind(plan.keep);
        }
    }
    interface.say(&format!("undone · {} files restored", plan.files.len()));
    interface.finished.push(String::new());
    if let Some(prompt) = prompt {
        interface.editor.clear();
        interface.editor.insert(&prompt);
    }
}

fn compact(interface: &mut Interface) {
    let Some(session) = interface.session.take() else {
        return;
    };
    if session.agent.history.is_empty() {
        interface.session = Some(session);
        interface.say("nothing to compact yet");
        return;
    }
    interface.compacting = true;
    interface.turn_started = Some(Instant::now());
    interface.turns += 1;
    host::start_compact(session, interface.sender.clone());
}

fn model(interface: &mut Interface, wanted: Option<&str>) {
    let Some(wanted) = wanted else {
        list_models(interface);
        return;
    };
    let name = wanted
        .parse::<usize>()
        .ok()
        .and_then(|number| interface.model_choices.get(number.wrapping_sub(1)).cloned())
        .unwrap_or_else(|| wanted.to_owned());
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let config = crate::config::load(&Paths::detect().config_file()).unwrap_or_default();
    match crate::providers::resolve(Some(&name), &config, &session.agent.client) {
        Ok(target) => session.agent.target = target,
        Err(_) => session.agent.target.model.clone_from(&name),
    }
    interface.model.clone_from(&session.agent.target.model);
    interface.say(&format!("model is now {}", interface.model));
}

fn list_models(interface: &mut Interface) {
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let endpoint = &session.agent.target.endpoint;
    let models = session.agent.client.list_models(
        &endpoint.base_url,
        endpoint.api_key.as_deref(),
        MODEL_LIST_TIMEOUT,
    );
    let Some(models) = models.filter(|models| !models.is_empty()) else {
        interface.say("this server does not list its models; /model provider/name switches anyway");
        return;
    };
    let current = interface.model.clone();
    for (index, model) in models.iter().enumerate() {
        let mark = if *model == current { "•" } else { " " };
        interface.say(&format!("{mark} {:>2}  {model}", index + 1));
    }
    interface.say("/model N switches");
    interface.model_choices = models;
}

fn first_line(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(60)
        .collect()
}
