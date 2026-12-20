use std::io::{IsTerminal, Read};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use serde_json::json;
use wick_agent::environment::{Environment, system_prompt};
use wick_agent::hooks::HookState;
use wick_agent::permissions::{DEFAULT_DENY, Mode, Permissions};
use wick_agent::rules::{RuleSources, rules};
use wick_agent::session::{self as sessions, SessionLog};
use wick_agent::{Agent, TurnEnd};
use wick_plugins::hooks::HookRunner;
use wick_plugins::hooks::settings::read_file;
use wick_tools::{Skills, ToolContext, Web, WebSettings};
use wick_wire::{Client, Usage, WireError};

use crate::cli::{Options, Resume};
use crate::config::Config;
use crate::paths::{Paths, project_key};
use crate::pricing::{Price, Spend};
use crate::print::{EXIT_CANCELLED, EXIT_ERROR, EXIT_USAGE, PrintHost, fail, print_hint};
use crate::{auth, clock, config, media, pricing, providers, trust};

/// The media backends, chosen in the background.
pub type MediaSlot = Arc<OnceLock<wick_tools::Media>>;

pub fn print_mode(options: &Options) -> ExitCode {
    if options.resume == Some(Resume::Choose(None)) {
        return list_for_print(options.json);
    }
    let (prompt, piped) = match read_prompt(options.prompt.as_deref().unwrap_or_default()) {
        Ok(parts) => parts,
        Err(message) => return fail(options.json, EXIT_USAGE, &message),
    };
    match prepare(options, false) {
        Ok((mut agent, skills, mcp, media)) => {
            let cancel = Arc::clone(&agent.cancel);
            watch_ctrl_c(cancel, options.json);
            let price = price_in_background(&agent);
            let tools = tool_context(&agent, media).with_skills(Arc::clone(&skills));
            mcp.wait_started();
            media::wait_chosen(&tools.media);
            media::offer_tools(&mut agent, &tools.media);
            crate::mcp::offer_tools(&mut agent, &mcp.servers);
            let mut host = PrintHost::new(tools, mcp.servers.clone(), options.json);
            let mut content = Vec::new();
            if agent.permissions.mode == wick_agent::permissions::Mode::Plan {
                content.push(wick_wire::ContentBlock::Text {
                    text: wick_agent::permissions::PLAN_ON.into(),
                });
            }
            match skills.user_note(prompt.trim()) {
                Some(Ok(note)) => {
                    if let Some(skill) = skills.started_by(prompt.trim()) {
                        agent.permissions.activate_skill(&skill.name);
                    }
                    content.push(wick_wire::ContentBlock::Text { text: note });
                }
                Some(Err(problem)) => return fail(options.json, EXIT_USAGE, &problem),
                None => {}
            }
            content.push(wick_wire::ContentBlock::Text { text: prompt });
            if let Some(text) = piped {
                content.push(wick_wire::ContentBlock::Text { text });
            }
            let message = wick_wire::Message {
                role: wick_wire::Role::User,
                content,
            };
            let end = agent.run_turn_with(message, &mut host);
            mcp.servers.shutdown();
            host.tools.jobs.kill_all();
            let mut spend = Spend::default();
            spend.add(&agent.usage, price.join().ok().flatten());
            report(&end, &agent, options.json, spend)
        }
        Err(message) => fail(options.json, EXIT_USAGE, &message),
    }
}

/// The prompt and the text piped into stdin; `-p -` takes the prompt itself from stdin.
fn read_prompt(given: &str) -> Result<(String, Option<String>), String> {
    let stdin = std::io::stdin();
    if given != "-" && stdin.is_terminal() {
        return Ok((given.to_owned(), None));
    }
    let mut piped = String::new();
    stdin
        .lock()
        .read_to_string(&mut piped)
        .map_err(|error| format!("cannot read stdin: {error}"))?;
    prompt_parts(given, piped)
}

fn prompt_parts(given: &str, piped: String) -> Result<(String, Option<String>), String> {
    if given != "-" {
        return Ok((
            given.to_owned(),
            Some(piped).filter(|text| !text.trim().is_empty()),
        ));
    }
    if piped.trim().is_empty() {
        return Err("-p - reads the prompt from stdin, and stdin was empty".into());
    }
    Ok((piped, None))
}

/// Looks up the model's price while the turn runs.
fn price_in_background(agent: &Agent) -> std::thread::JoinHandle<Option<Price>> {
    let client = agent.client.clone();
    let target = agent.target.clone();
    std::thread::spawn(move || {
        let config = config::load(&Paths::detect().config_file()).unwrap_or_default();
        pricing::find_price(&client, &target, &config)
    })
}

/// The agent for this session, the skills found for it, the MCP servers starting in the
/// background and the media backends being chosen in the background. `interactive` lets it ask whether to
/// trust the project's own files.
pub fn prepare(
    options: &Options,
    interactive: bool,
) -> Result<(Agent, Arc<Skills>, crate::mcp::Mcp, MediaSlot), String> {
    let root = std::env::current_dir().map_err(|error| format!("no working folder: {error}"))?;
    let detecting = detect_environment(root.clone());
    let paths = Paths::detect();
    let config = config::load(&paths.config_file())?;
    let client = Client::new();
    let target = choose_target(options, &config, &client, &paths)?;
    client.gate().set_limit(providers::request_limit(
        config.limits.parallel_requests,
        &target.endpoint.base_url,
        None,
    ));
    let permissions = permissions(options, &config)?;
    config.sandbox()?;
    config.effort()?;
    let session = open_session(&root, &target.model)?;
    let (skills, trusted) = trust::skills(&root, &config, &paths, interactive);
    let mut tools = wick_tools::specs();
    tools.extend(Web::new(web_settings(&config)?).specs());
    tools.push(wick_agent::turn::subagent::spec());
    tools.extend(skills.spec());
    let media = start_media(&config, &target, &paths);
    let cancel = Arc::new(AtomicBool::new(false));
    let hooks = hooks(&config, &cancel)?;
    let rules_text = rules(&root, &rule_sources(&config, &paths));
    let window = context_window(&config, &target, &client, interactive);
    let environment = detected(detecting)?;
    let mut agent = Agent {
        client,
        system: system_prompt(&environment, &rules_text, &skills.catalog()),
        tools,
        target,
        permissions,
        blobs: paths.blobs(),
        sees_images: true,
        subagent: false,
        cache: wick_agent::cache::CacheDoctor::default(),
        budget: wick_agent::ContextBudget::new(window, config.limits.compact_at),
        root,
        history: Vec::new(),
        session: Some(session),
        cancel,
        usage: Usage::default(),
        hooks,
    };
    agent.permissions.set_skill_rules(skills.allowed_tools());
    resume(&mut agent, options.resume.as_ref())?;
    let source = if agent.history.is_empty() {
        "startup"
    } else {
        "resume"
    };
    agent.start_session(source);
    let mcp = crate::mcp::start(
        &config.mcp,
        &agent.root,
        trusted,
        &crate::providers::key_variables(&config),
    );
    Ok((agent, Arc::new(skills), mcp, media))
}

/// The project's git state takes two `git` runs, so it is read while the rest starts up.
fn detect_environment(root: std::path::PathBuf) -> std::thread::JoinHandle<Environment> {
    std::thread::spawn(move || Environment::detect(root, clock::today()))
}

fn detected(detecting: std::thread::JoinHandle<Environment>) -> Result<Environment, String> {
    detecting
        .join()
        .map_err(|_| "reading the project's git state failed".to_owned())
}

/// The user's rule files when `[rules] home` allows them, and the folders imports may reach.
fn rule_sources(config: &Config, paths: &Paths) -> RuleSources {
    let home = crate::paths::home();
    let user_files = if config.rules.home {
        paths.user_rule_files(home.as_deref())
    } else {
        Vec::new()
    };
    RuleSources { user_files, home }
}

/// `-m`, else the configured model, else the one last chosen with `/model` while it still
/// resolves, else a local server.
fn choose_target(
    options: &Options,
    config: &Config,
    client: &Client,
    paths: &Paths,
) -> Result<wick_agent::ModelTarget, String> {
    let wanted = options.model.as_deref().or(config.model_name());
    if wanted.is_none()
        && let Some(target) = providers::remembered(paths)
            .and_then(|name| providers::resolve(Some(&name), config, client).ok())
    {
        return Ok(target);
    }
    providers::resolve(wanted, config, client)
}

/// The media backends for the chat model, chosen in the background.
fn start_media(config: &Config, target: &wick_agent::ModelTarget, paths: &Paths) -> MediaSlot {
    let chat = media::Chat {
        provider: target.endpoint.provider.clone(),
        model: target.model.clone(),
    };
    media::start(config, chat, paths.state.join("media-models.json"))
}

/// The context size known before the first request. Print mode asks a local server, which
/// answers at once; the interface asks any server in the background.
fn context_window(
    config: &Config,
    target: &wick_agent::ModelTarget,
    client: &Client,
    interactive: bool,
) -> Option<u64> {
    let endpoint = &target.endpoint;
    let reported = (!interactive && providers::is_local(&endpoint.base_url))
        .then(|| {
            client
                .model_facts(&endpoint.base_url, None, &target.model)
                .window
        })
        .flatten();
    providers::context_window(config, target, reported)
}

/// Hooks from the config and from the settings files it names.
fn hooks(config: &Config, cancel: &Arc<AtomicBool>) -> Result<HookState, String> {
    let home =
        std::env::var_os("HOME").map_or_else(std::path::PathBuf::new, std::path::PathBuf::from);
    let mut sources = vec![config.hooks.clone()];
    for path in config.hook_paths(&home)? {
        sources.push(read_file(&path)?);
    }
    let runner = HookRunner::new(&sources, Arc::clone(cancel))?;
    Ok(if runner.is_empty() {
        HookState::default()
    } else {
        HookState::new(Box::new(runner))
    })
}

fn list_for_print(json: bool) -> ExitCode {
    let root = std::env::current_dir().unwrap_or_default();
    let saved = sessions::list(&Paths::detect().project_sessions(&root));
    if saved.is_empty() {
        return fail(json, EXIT_USAGE, "no earlier conversations in this folder");
    }
    if json {
        return fail(
            json,
            EXIT_USAGE,
            "-r without an ID lists the conversations; run wick -r ID -p \"…\" to continue one",
        );
    }
    for (index, session) in saved.iter().take(sessions::LISTED).enumerate() {
        println!("{:>2}  {}  {}", index + 1, session.id, session.title);
    }
    eprintln!("wick -r N -p \"…\" continues one");
    ExitCode::from(EXIT_USAGE)
}

/// `-c` takes the newest conversation, `-r ID` a chosen one; `-r` alone is left to the caller.
fn resume(agent: &mut Agent, wanted: Option<&Resume>) -> Result<(), String> {
    let saved = match wanted {
        None | Some(Resume::Choose(None)) => return Ok(()),
        Some(Resume::Latest) => sessions::list(&Paths::detect().project_sessions(&agent.root))
            .into_iter()
            .next()
            .ok_or("no earlier conversation in this folder")?,
        Some(Resume::Choose(Some(id))) => {
            sessions::find(&Paths::detect().project_sessions(&agent.root), id)
                .ok_or_else(|| format!("no conversation {id} in this folder; wick -r lists them"))?
        }
    };
    sessions::resume(agent, &saved)
        .map_err(|error| format!("cannot open {}: {error}", saved.path.display()))
}

fn open_session(root: &std::path::Path, model: &str) -> Result<SessionLog, String> {
    SessionLog::create(
        &Paths::detect().sessions(&project_key(root)),
        &clock::session_id(),
        json!({"cwd": root, "wick": env!("CARGO_PKG_VERSION"), "model": model}),
    )
    .map_err(|error| format!("cannot create the session file: {error}"))
}

/// The tools' context for `agent`, with the sandbox from the config; `prepare` already refused
/// a broken one.
pub fn tool_context(agent: &Agent, media: MediaSlot) -> ToolContext {
    let paths = Paths::detect();
    let config = config::load(&paths.config_file()).unwrap_or_default();
    let web = web_settings(&config).unwrap_or_default();
    ToolContext::new(agent.root.clone(), paths.spill())
        .with_cancel(Arc::clone(&agent.cancel))
        .with_sandbox(config.sandbox().unwrap_or_default())
        .with_media(media, agent.blobs.clone())
        .with_web(Arc::new(Web::new(web)))
}

/// `[web]` with the search key from the environment, or saved with `wick login`.
fn web_settings(config: &Config) -> Result<WebSettings, String> {
    config.web(|backend| {
        backend
            .key_variable()
            .and_then(|variable| std::env::var(variable).ok())
            .filter(|key| !key.is_empty())
            .or_else(|| auth::key(backend.name()))
    })
}

/// Forgets the conversation and starts a new session file, keeping model and rules.
pub fn restart(agent: &mut Agent) {
    agent.history.clear();
    agent.usage = Usage::default();
    agent.cache.forget();
    agent.session = open_session(&agent.root, &agent.target.model).ok();
    agent.start_session("clear");
}

fn permissions(options: &Options, config: &Config) -> Result<Permissions, String> {
    let mode_name = options.mode.as_deref().unwrap_or(&config.permissions.mode);
    let mode = Mode::parse(mode_name)
        .ok_or_else(|| format!("unknown mode '{mode_name}'; use ask, auto-edit, plan or yolo"))?;
    let mut deny: Vec<String> = DEFAULT_DENY.iter().map(|rule| (*rule).to_owned()).collect();
    deny.extend(config.permissions.deny.iter().cloned());
    Ok(Permissions::new(
        mode,
        &config.permissions.allow,
        &config.permissions.ask,
        &deny,
    ))
}

/// First Ctrl+C cancels the turn, the second one leaves at once.
fn watch_ctrl_c(cancel: Arc<AtomicBool>, json: bool) {
    let presses = AtomicUsize::new(0);
    let _ = ctrlc::set_handler(move || {
        cancel.store(true, Ordering::Relaxed);
        if presses.fetch_add(1, Ordering::Relaxed) > 0 {
            let _ = fail(json, EXIT_CANCELLED, "cancelled");
            std::process::exit(i32::from(EXIT_CANCELLED));
        }
        eprintln!("\n  cancelling… press Ctrl+C again to quit");
    });
}

fn report(end: &TurnEnd, agent: &Agent, json: bool, spend: Spend) -> ExitCode {
    let (code, answer, error) = match end {
        TurnEnd::Answered { text } => (0, text.clone(), None),
        TurnEnd::Cancelled => (EXIT_CANCELLED, String::new(), Some("cancelled".to_owned())),
        TurnEnd::StepLimit => (
            EXIT_ERROR,
            String::new(),
            Some("stopped after too many steps".to_owned()),
        ),
        TurnEnd::Blocked { reason } => (
            EXIT_ERROR,
            String::new(),
            Some(format!("blocked by a hook: {reason}")),
        ),
        TurnEnd::Failed(WireError::Permanent { message, hint }) => (
            EXIT_ERROR,
            String::new(),
            Some(format!("{message} · {}", print_hint(hint))),
        ),
        TurnEnd::Failed(WireError::Transient { message, .. }) => (
            EXIT_ERROR,
            String::new(),
            Some(format!("{message} · gave up after retries")),
        ),
    };
    let session = agent
        .session
        .as_ref()
        .map(|log| log.path.display().to_string());
    if json {
        let usage = agent.usage;
        println!(
            "{}",
            json!({"answer": answer, "error": error, "exit": code, "usage": usage, "cost_usd": spend.known(), "session": session})
        );
    } else if let Some(error) = &error {
        eprintln!("wick: {error}");
    }
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn piped_text_follows_the_prompt_and_dash_takes_it_as_the_prompt() {
        assert_eq!(
            prompt_parts("explain", "log line\n".into()),
            Ok(("explain".into(), Some("log line\n".into())))
        );
        assert_eq!(
            prompt_parts("explain", " \n".into()),
            Ok(("explain".into(), None))
        );
        assert_eq!(
            prompt_parts("-", "fix it".into()),
            Ok(("fix it".into(), None))
        );
        assert!(prompt_parts("-", String::new()).is_err());
    }
}
