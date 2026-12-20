//! The `/` commands.

use std::time::{Duration, Instant};

use super::Interface;
use super::host;
use crate::paths::Paths;
use crate::render;
use crate::style::Color;
use wick_agent::session::{self as sessions, LISTED};

const HELP: [&str; 14] = [
    "Enter sends · Shift+Enter or Ctrl+J new line · ↑ ↓ history · Ctrl+G opens $EDITOR",
    "Esc stops the turn · Ctrl+C clears the input, then quits · Shift+Tab switches the mode",
    "/new           start a new conversation",
    "/resume [N]    list earlier conversations here, or continue number N",
    "/undo [N]      take back the last turn, or N turns: messages and file changes",
    "/compact       replace the conversation with a summary to free the context",
    "/model [NAME]  list the server's models, or switch to NAME or a number",
    "/plan          plan without changing anything; again to go back",
    "/status        model, mode, tokens and the session file",
    "/help          this list",
    "/quit          leave (Ctrl+D also works)",
    "",
    "wick -c continues the last conversation, wick -r ID a chosen one",
    "",
];
/// Newest turns kept word for word when compacting: at most this, and a quarter of the window.
const KEEP_RECENT_TOKENS: u64 = 20_000;
/// Share of the window at which old tool outputs are cleared.
const MASK_AT: f64 = 0.6;
const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(3);

/// A question the interface asks before doing something that changes files.
pub enum Confirm {
    Undo(usize),
}

pub fn run(interface: &mut Interface, line: &str) {
    let mut words = line.split_whitespace();
    let name = words.next().unwrap_or_default();
    let argument = words.next();
    let needs_session = ["/new", "/resume", "/undo", "/compact", "/model", "/plan"];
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
        "/undo" => propose_undo(interface, argument),
        "/compact" => compact(interface),
        "/model" => model(interface, argument),
        "/plan" => interface.toggle_plan(),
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

fn propose_undo(interface: &mut Interface, turns: Option<&str>) {
    let turns = turns.and_then(|turns| turns.parse().ok()).unwrap_or(1);
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some(plan) = session.checkpoints.plan(turns) else {
        interface.say("nothing to undo in this conversation");
        return;
    };
    let too_big = !plan.saved && session.checkpoints.is_too_big();
    let prompt = interface.prompt_at(plan.keep).unwrap_or_default();
    let what = if plan.turns == 1 {
        "the turn".to_owned()
    } else {
        format!("{} turns, back to", plan.turns)
    };
    interface.say(&format!("undo {what} “{}”", first_line(&prompt)));
    if too_big {
        interface.say("this folder has over 100000 files, so files were not saved; only the conversation goes back");
    } else if !plan.saved {
        interface.say("no files changed; only the conversation goes back");
    }
    let large = session_large_files(interface);
    if large > 0 {
        interface.say(&format!(
            "{large} files over 5 MB are not saved and stay as they are"
        ));
    }
    for (status, path) in &plan.files {
        let what = match status {
            'A' => "delete, it was created",
            'D' => "bring back, it was deleted",
            _ => "restore",
        };
        interface.say(&format!("  {path}  {what}"));
    }
    interface.confirm = Some(Confirm::Undo(plan.turns));
}

fn session_large_files(interface: &Interface) -> usize {
    interface
        .session
        .as_ref()
        .map_or(0, |session| session.checkpoints.large_files())
}

/// Answers a pending confirmation: `true` does it.
pub fn confirm(interface: &mut Interface, accepted: bool) {
    let Some(Confirm::Undo(turns)) = interface.confirm.take() else {
        return;
    };
    if !accepted {
        interface.say("left as it was");
        return;
    }
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some(plan) = session.checkpoints.undo(turns) else {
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

pub fn compact(interface: &mut Interface) {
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
    let keep = interface.window.map_or(KEEP_RECENT_TOKENS, |window| {
        (window / 4).min(KEEP_RECENT_TOKENS)
    });
    host::start_compact(session, keep, interface.sender.clone());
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
    detect_window(interface);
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

/// Learns the model's context size, from the config or the local server, and whether it takes
/// images; the server is asked in the background.
pub fn detect_window(interface: &mut Interface) {
    let config = crate::config::load(&Paths::detect().config_file()).unwrap_or_default();
    interface.compact_at = config.limits.compact_at;
    interface.window = config.limits.context_window;
    interface.sees_images = None;
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let client = session.agent.client.clone();
    let base_url = session.agent.target.endpoint.base_url.clone();
    let model = session.agent.target.model.clone();
    let sender = interface.sender.clone();
    std::thread::spawn(move || {
        let _ = sender.send(host::Message::Model(client.model_facts(&base_url, &model)));
    });
}

/// After a turn, frees context in two steps, as the window fills: first old tool outputs are
/// cleared (they can be fetched again), then the older conversation becomes a summary.
pub fn relieve_context(interface: &mut Interface) {
    let Some(window) = interface.window.filter(|window| *window > 0) else {
        return;
    };
    let share = |context: u64| context as f64 / window as f64;
    if share(interface.context) >= MASK_AT
        && let Some(session) = interface.session.as_mut()
    {
        let masked = session.agent.mask_old_outputs(window * 3 / 10, window / 10);
        if masked.outputs > 0 {
            interface.context = interface.context.saturating_sub(masked.tokens);
            interface.say(&format!(
                "cleared {} old tool outputs · about {} tokens freed; they can be fetched again",
                masked.outputs,
                render::thousands(masked.tokens)
            ));
        }
    }
    let used = share(interface.context);
    if used >= interface.compact_at {
        interface.say(&format!(
            "the context is {:.0}% full; compacting the conversation",
            used * 100.0
        ));
        compact(interface);
    }
}

fn first_line(text: &str) -> String {
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(60)
        .collect()
}
