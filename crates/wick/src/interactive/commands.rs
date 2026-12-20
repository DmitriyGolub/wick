//! The `/` commands.

use std::time::{Duration, Instant};

use super::Interface;
use super::host;
use super::settings;
use super::skills;
use crate::paths::Paths;
use crate::render;
use crate::style::Color;
use wick_agent::session::{self as sessions, LISTED};

const KEYS: [&str; 3] = [
    "Enter sends · Shift+Enter, Ctrl+J or \\ Enter new line · ↑ ↓ history · Ctrl+R search",
    "Esc stops the turn · Ctrl+C clears the input, twice quits · Shift+Tab switches the mode",
    "Ctrl+G or Ctrl+X Ctrl+E opens $EDITOR · Ctrl+K Ctrl+Y cut and paste · Ctrl+Z suspends",
];
/// Newest turns kept word for word when compacting, as Codex (20 000 tokens of user messages)
/// and pi (`keepRecentTokens` 20 000) do; at most a quarter of a small window.
const KEEP_RECENT_TOKENS: u64 = 20_000;
/// Room left free for the next replies and tool outputs: opencode keeps 15% of the window and at
/// least 16 000 tokens (`RESERVE_SHARE`, `RESERVE_MIN`), pi 16 384. One `read` alone can bring
/// 50 KiB, about 12 000 tokens.
const RESERVE_PERCENT: u64 = 15;
const RESERVE_MIN: u64 = 16_000;
/// Clearing old outputs changes the cached prefix, so it happens only when this much comes
/// free, as opencode's `PRUNE_MINIMUM`; at most a tenth of a small window.
const CLEAR_AT_LEAST: u64 = 20_000;
const MODELS_PER_PROVIDER: usize = 25;
const MODEL_LIST_TIMEOUT: Duration = Duration::from_secs(3);

/// A question the interface asks before doing something that changes files.
pub enum Confirm {
    Undo(usize),
}

pub fn run(interface: &mut Interface, line: &str) {
    let mut words = line.split_whitespace();
    let name = words.next().unwrap_or_default();
    let argument = words.next();
    let needs_session = [
        "/new", "/clear", "/resume", "/undo", "/compact", "/model", "/plan", "/effort", "/mode",
    ];
    if needs_session.contains(&name) && interface.session.is_none() {
        interface.say("wait for the turn to end");
        return;
    }
    match name {
        "/quit" | "/exit" | "/q" => interface.quit = true,
        "/help" => help(interface),
        "/new" | "/clear" => new_conversation(interface),
        "/status" => settings::status(interface),
        "/effort" => settings::effort(interface, argument),
        "/resume" => resume(interface, argument),
        "/undo" => propose_undo(interface, argument),
        "/compact" if argument == Some("summary") => compact(interface),
        "/compact" => {
            if !fold(interface) {
                interface.say("nothing older than the last turns to fold");
            }
        }
        "/model" => model(interface, argument),
        "/plan" => interface.toggle_plan(),
        "/mode" => interface.mode_command(argument),
        "/skills" => skills::list(interface),
        "/remote" => super::remote::command(interface, argument),
        other => {
            if !skills::start(interface, line) {
                interface.say(&format!("unknown command {other}; / lists them"));
            }
        }
    }
}

impl Interface {
    pub(super) fn say(&mut self, text: &str) {
        let line = format!("  {}", self.painter.paint(Color::Dim, text));
        self.finished.push(line);
    }
}

fn help(interface: &mut Interface) {
    for line in KEYS {
        interface.say(line);
    }
    for (usage, hint) in super::completion::COMMANDS {
        interface.say(&format!("{usage:<17}{hint}"));
    }
    interface.say(&format!(
        "{:<17}start the skill NAME, with TEXT as its arguments",
        "/NAME [TEXT]"
    ));
    interface.say("");
    interface.say("type / for a list that narrows as you type · Tab completes, Enter runs");
    interface.say("wick -c continues the last conversation, wick -r ID a chosen one");
    interface.finished.push(String::new());
}

fn new_conversation(interface: &mut Interface) {
    if let Some(session) = interface.session.as_mut() {
        crate::run::restart(&mut session.agent);
        session.checkpoints.clear();
    }
    interface.usage = wick_wire::Usage::default();
    interface.spend = crate::pricing::Spend::default();
    interface.context = 0;
    interface.shell_notes.clear();
    interface.say("new conversation");
    interface.finished.push(String::new());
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
            interface.usage = wick_wire::Usage::default();
            interface.spend = crate::pricing::Spend::default();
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
            "{} over 5 MB not saved, left as they are",
            files(large)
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
        session.save_checkpoints();
    }
    interface.say(&format!("undone · {} restored", files(plan.files.len())));
    interface.finished.push(String::new());
    if let Some(prompt) = prompt {
        interface.editor.clear();
        interface.editor.insert(&prompt);
        interface.hints.undone_prompt = true;
    }
}

/// Folds older turns at once, without the model; true when something was folded.
fn fold(interface: &mut Interface) -> bool {
    let keep = keep_tokens(interface);
    let Some(session) = interface.session.as_mut() else {
        return false;
    };
    let Some(folded) = session.agent.fold(keep) else {
        return false;
    };
    session.checkpoints.clear();
    session.save_checkpoints();
    interface.context = interface
        .context
        .saturating_sub(folded.before.saturating_sub(folded.after));
    interface.say(&format!(
        "folded older turns · {} → {} tokens; tool output was dropped, the words were kept",
        render::thousands(folded.before),
        render::thousands(folded.after)
    ));
    true
}

fn keep_tokens(interface: &Interface) -> u64 {
    interface.window.map_or(KEEP_RECENT_TOKENS, |window| {
        (window / 4).min(KEEP_RECENT_TOKENS)
    })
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
    let keep = keep_tokens(interface);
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
    let target = if name.contains('/') {
        crate::providers::resolve(Some(&name), &config, &session.agent.client)
    } else {
        Err(String::new())
    };
    session.agent.cache.expect("the model was switched");
    match target {
        Ok(mut target) => {
            target.effort = session.agent.target.effort;
            session.agent.target = target;
        }
        Err(error) if !error.is_empty() && !is_model_path(&name, &config) => {
            interface.say(&error);
            return;
        }
        Err(_) => {
            let endpoint = &session.agent.target.endpoint;
            let known = session.agent.client.list_models(
                &endpoint.base_url,
                endpoint.api_key.as_deref(),
                MODEL_LIST_TIMEOUT,
            );
            if known.is_some_and(|models| !models.is_empty() && !models.contains(&name)) {
                interface.say(&format!(
                    "{name} is not a model of this server; /model lists them"
                ));
                return;
            }
            session.agent.target.model.clone_from(&name);
        }
    }
    interface.model.clone_from(&session.agent.target.model);
    interface.say(&format!("model is now {}", interface.model));
    detect_window(interface);
}

/// The models of every provider wick can reach, asked in parallel, as `provider/model`.
/// A name like `qwen/qwen3.5-9b` that is a model of the current server, not `provider/model`.
fn is_model_path(name: &str, config: &crate::config::Config) -> bool {
    let provider = name.split('/').next().unwrap_or_default();
    !crate::providers::is_known(provider, config)
}

fn list_models(interface: &mut Interface) {
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let client = session.agent.client.clone();
    let current = interface.model.clone();
    let sender = interface.sender.clone();
    interface.say("asking the providers for their models…");
    std::thread::spawn(move || {
        let (lines, choices) = gather_models(&client, &current);
        let _ = sender.send(host::Message::Models { lines, choices });
    });
}

/// Asks every reachable provider at once and lays out the numbered list.
fn gather_models(client: &wick_wire::Client, current: &str) -> (Vec<String>, Vec<String>) {
    let config = crate::config::load(&Paths::detect().config_file()).unwrap_or_default();
    let askers: Vec<_> = crate::providers::reachable(&config)
        .into_iter()
        .map(|(provider, base_url, key)| {
            let client = client.clone();
            std::thread::spawn(move || {
                let models = client
                    .list_models(&base_url, key.as_deref(), MODEL_LIST_TIMEOUT)
                    .unwrap_or_default();
                (provider, models)
            })
        })
        .collect();
    let mut lines = Vec::new();
    let mut choices = Vec::new();
    for (provider, models) in askers.into_iter().filter_map(|asker| asker.join().ok()) {
        if models.is_empty() {
            continue;
        }
        lines.push(provider.clone());
        for model in models.iter().take(MODELS_PER_PROVIDER) {
            choices.push(format!("{provider}/{model}"));
            let mark = if model == current { "•" } else { " " };
            lines.push(format!("{mark} {:>3}  {model}", choices.len()));
        }
        if models.len() > MODELS_PER_PROVIDER {
            lines.push(format!(
                "       … {} more: /model {provider}/NAME",
                models.len() - MODELS_PER_PROVIDER
            ));
        }
    }
    if choices.is_empty() {
        lines.push(
            "no provider answered; /model provider/name switches anyway, wick login PROVIDER saves a key"
                .into(),
        );
    } else {
        lines.push("/model N switches · wick login PROVIDER adds a provider's key".into());
    }
    (lines, choices)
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
    interface.price = None;
    let target = session.agent.target.clone();
    let pricer = (client.clone(), sender.clone());
    let cap = config.limits.parallel_requests;
    std::thread::spawn(move || {
        let facts = client.model_facts(&base_url, &model);
        let limit = crate::providers::request_limit(cap, &base_url, facts.slots);
        client.gate().set_limit(limit);
        let _ = sender.send(host::Message::Model(facts));
    });
    std::thread::spawn(move || {
        let (client, sender) = pricer;
        let price = crate::pricing::find_price(&client, &target, &config);
        let _ = sender.send(host::Message::Price(price));
    });
}

/// The context size at which wick frees room: `limits.compact_at` of the window when set,
/// otherwise the window less the reserve. A window smaller than twice the reserve keeps half.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a share of the window, clamped to it"
)]
fn limit(interface: &Interface, window: u64) -> u64 {
    if let Some(share) = interface.compact_at {
        return (window as f64 * share.clamp(0.0, 1.0)) as u64;
    }
    let reserve = (window * RESERVE_PERCENT / 100).max(RESERVE_MIN);
    window.saturating_sub(reserve).max(window / 2)
}

/// After a turn, once the context passes the limit, frees room in steps and stops as soon as it
/// is below: old tool outputs are cleared, then older turns are folded, and only then does the
/// model summarize. Every step rewrites the cached prefix, so the cheapest goes first.
pub fn relieve_context(interface: &mut Interface) {
    let Some(window) = interface.window.filter(|window| *window > 0) else {
        return;
    };
    let limit = limit(interface, window);
    if interface.context < limit {
        return;
    }
    let keep = keep_tokens(interface);
    if let Some(session) = interface.session.as_mut() {
        let masked = session
            .agent
            .mask_old_outputs(keep, CLEAR_AT_LEAST.min(window / 10));
        if masked.outputs > 0 {
            interface.context = interface.context.saturating_sub(masked.tokens);
            interface.say(&format!(
                "cleared {} old tool outputs · about {} tokens freed; they can be fetched again",
                masked.outputs,
                render::thousands(masked.tokens)
            ));
        }
    }
    if interface.context >= limit {
        fold(interface);
    }
    if interface.context >= limit {
        interface.say(&format!(
            "the context is still {}% full; the model summarizes the conversation",
            interface.context * 100 / window
        ));
        compact(interface);
    }
}

fn files(count: usize) -> String {
    if count == 1 {
        "1 file".to_owned()
    } else {
        format!("{count} files")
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
