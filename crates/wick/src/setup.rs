//! One start for print mode and the interface: the config, the model, the agent, its tools,
//! and the MCP servers and media backends that start in the background.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

use serde_json::json;
use wick_agent::environment::{Environment, fit_files, system_prompt};
use wick_agent::hooks::HookState;
use wick_agent::permissions::{Mode, Permissions, default_deny};
use wick_agent::rules::{RuleSources, rules};
use wick_agent::session::{self as sessions, SessionLog};
use wick_agent::{Agent, ModelTarget};
use wick_plugins::hooks::HookRunner;
use wick_plugins::hooks::settings::read_file;
use wick_tools::{Skills, ToolContext, Web, WebSettings};
use wick_wire::{Client, Usage};

use crate::cli::{Options, Resume};
use crate::config::Config;
use crate::paths::{Paths, project_key};
use crate::{auth, clock, config, media, providers, trust};

/// The media backends, chosen in the background.
pub type MediaSlot = Arc<OnceLock<wick_tools::Media>>;

/// Everything a session starts with.
pub struct Setup {
    pub agent: Agent,
    /// The tools' context, with the skills, the sandbox, the web and the media backends.
    pub tools: ToolContext,
    pub mcp: crate::mcp::Mcp,
    /// The model and where it came from, for the start screen.
    pub model_line: String,
}

/// Prepares the session; `interactive` lets it ask whether to trust the project's own files.
pub fn prepare(options: &Options, interactive: bool) -> Result<Setup, String> {
    let root = std::env::current_dir().map_err(|error| format!("no working folder: {error}"))?;
    let detecting = detect_environment(root.clone());
    let paths = Paths::detect();
    let config = config::load(&paths.config_file())?;
    let client = Client::new();
    let (target, model_line) = choose_target(options, &config, &client, &paths, interactive)?;
    client.gate().set_limit(providers::request_limit(
        config.limits.parallel_requests,
        &target.endpoint.base_url,
        None,
    ));
    let permissions = permissions(options, &config, &root)?;
    let sandbox = config.sandbox()?;
    config.effort()?;
    let (skills, trusted) = trust::skills(&root, &config, &paths, interactive);
    let skills = Arc::new(skills);
    let web = Arc::new(Web::new(web_settings(&config)?));
    let media = start_media(&config, &target, &paths);
    let mut agent = new_agent(client, target, root, permissions, &config, interactive)?;
    let mut environment = detected(detecting)?;
    environment.files = fit_files(
        std::mem::take(&mut environment.files),
        listing_characters(agent.budget.window),
    );
    equip(&mut agent, &environment, &skills, &web, &config, &paths);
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
        &providers::key_variables(&config),
    );
    let browser = crate::browser::browser(&config.browser, &paths, !small_tools(&config, &agent));
    let browser = Arc::new(browser);
    let mut tools = ToolContext::new(agent.root.clone(), paths.spill())
        .with_cancel(Arc::clone(&agent.cancel))
        .with_sandbox(sandbox)
        .with_media(media, agent.blobs.clone())
        .with_web(web)
        .with_browser(browser)
        .with_skills(skills);
    tools.limits.bash_yield_secs = config.tools.bash_yield_secs;
    crate::browser::offer_tool(&mut agent, &tools);
    Ok(Setup {
        agent,
        tools,
        mcp,
        model_line,
    })
}

/// The agent with its session file and hooks, before its prompt and tools.
fn new_agent(
    client: Client,
    target: ModelTarget,
    root: std::path::PathBuf,
    permissions: Permissions,
    config: &Config,
    interactive: bool,
) -> Result<Agent, String> {
    let session = open_session(&root, &target.model)?;
    let window = context_window(config, &target, &client, interactive);
    let cancel = Arc::new(AtomicBool::new(false));
    Ok(Agent {
        client,
        system: String::new(),
        tools: Vec::new(),
        target,
        permissions,
        blobs: Paths::detect().blobs(),
        sees_images: true,
        subagent: false,
        cache: wick_agent::cache::CacheDoctor::default(),
        budget: wick_agent::ContextBudget::new(window, config.limits.compact_at),
        loops: config.limits.loops(),
        root,
        history: Vec::new(),
        session: Some(session),
        hooks: hooks(config, &cancel)?,
        cancel,
        usage: Usage::default(),
    })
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

/// The share of the window the names at the top of the project may take: one in a hundred
/// keeps a big folder's listing small next to the files the model will read.
const LISTING_SHARE: u64 = 100;
/// A window wick does not know yet is taken as a small one, so the listing never crowds it.
const UNKNOWN_WINDOW: u64 = 32_768;
const CHARACTERS_PER_TOKEN: u64 = 4;

fn listing_characters(window: Option<u64>) -> usize {
    let tokens = window.unwrap_or(UNKNOWN_WINDOW) / LISTING_SHARE;
    usize::try_from(tokens * CHARACTERS_PER_TOKEN).unwrap_or(usize::MAX)
}

/// The system prompt with the rules and skills, and the tools the model may call.
fn equip(
    agent: &mut Agent,
    environment: &Environment,
    skills: &Skills,
    web: &Web,
    config: &Config,
    paths: &Paths,
) {
    let rules_text = rules(&agent.root, &rule_sources(config, paths));
    agent.system = system_prompt(environment, &rules_text, &skills.catalog());
    crate::output_style::apply(&mut agent.system, crate::output_style::saved(paths));
    agent.tools = wick_tools::specs();
    agent.tools.extend(web.specs());
    if !small_tools(config, agent) {
        agent.tools.push(wick_agent::turn::subagent::spec());
    }
    agent.tools.extend(skills.spec());
    if config.tools.plan {
        agent.tools.push(wick_tools::plan_spec());
    }
    agent.permissions.set_skill_rules(skills.allowed_tools());
}

/// `[tools] small`, or else whether the model runs on a local server.
fn small_tools(config: &Config, agent: &Agent) -> bool {
    config
        .tools
        .small
        .unwrap_or_else(|| providers::is_local(&agent.target.endpoint.base_url))
}

/// The user's rule files when `[rules] home` allows them, and the folders imports may reach.
pub fn rule_sources(config: &Config, paths: &Paths) -> RuleSources {
    let home = crate::paths::home();
    let user_files = if config.rules.home {
        paths.user_rule_files(home.as_deref())
    } else {
        Vec::new()
    };
    RuleSources { user_files, home }
}

/// `-m`, else the configured model, else the one last chosen with `/model` while it still
/// resolves, else a local server; with the line the start screen shows for it. With none of
/// them the interface starts without a model and asks for a provider.
fn choose_target(
    options: &Options,
    config: &Config,
    client: &Client,
    paths: &Paths,
    interactive: bool,
) -> Result<(ModelTarget, String), String> {
    let resolve = |wanted: &str| providers::resolve(Some(wanted), config, client);
    if let Some(wanted) = &options.model {
        return Ok((resolve(wanted)?, format!("{wanted} · from -m")));
    }
    if let Some(wanted) = config.model_name() {
        return Ok((resolve(wanted)?, format!("{wanted} · from config")));
    }
    if let Some((name, target)) = providers::remembered(paths)
        .and_then(|name| resolve(&name).ok().map(|target| (name, target)))
    {
        return Ok((target, format!("{name} · chosen with /model")));
    }
    let target = match providers::resolve(None, config, client) {
        Ok(target) => target,
        Err(_) if interactive => {
            let line = "no model yet · pick a provider below".to_owned();
            return Ok((providers::no_model_target(config), line));
        }
        Err(error) => return Err(error),
    };
    let port = providers::port(&target.endpoint.base_url);
    let line = format!("{} · local server on :{port}", target.model);
    Ok((target, line))
}

/// The media backends for the chat model, chosen in the background.
fn start_media(config: &Config, target: &ModelTarget, paths: &Paths) -> MediaSlot {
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
    target: &ModelTarget,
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
pub fn hooks(config: &Config, cancel: &Arc<AtomicBool>) -> Result<HookState, String> {
    let home =
        std::env::var_os("HOME").map_or_else(std::path::PathBuf::new, std::path::PathBuf::from);
    let mut sources = vec![config.hooks.events.clone()];
    for path in config.hook_paths(&home)? {
        sources.push(read_file(&path)?);
    }
    let mut runner =
        HookRunner::new(&sources, Arc::clone(cancel))?.hiding(&providers::key_variables(config));
    if config.hooks.pass_keys {
        runner = runner.passing_keys();
    }
    Ok(if runner.is_empty() {
        HookState::default()
    } else {
        HookState::new(Box::new(runner))
    })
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

fn permissions(options: &Options, config: &Config, root: &Path) -> Result<Permissions, String> {
    let mode_name = options.mode.as_deref().unwrap_or(&config.permissions.mode);
    let mode = Mode::parse(mode_name)
        .ok_or_else(|| format!("unknown mode '{mode_name}'; use ask, auto-edit, plan or yolo"))?;
    wick_agent::permissions::configure(&config.command_additions());
    let mut deny = default_deny();
    deny.extend(config.permissions.deny.iter().cloned());
    let mut permissions = Permissions::new(
        mode,
        &config.permissions.allow,
        &config.permissions.ask,
        &deny,
    );
    permissions.add_project_grants(&config.project_grants(&trust::project_folder(root)));
    Ok(permissions)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_model_comes_from_the_flag_then_the_config_then_the_last_choice() {
        let folder = tempfile::tempdir().unwrap();
        let paths = Paths {
            config: folder.path().join("config"),
            state: folder.path().join("state"),
        };
        let client = Client::new();
        let mut config: Config = toml::from_str(
            "model = \"hub/big\"\n[providers.hub]\nbase_url = \"http://127.0.0.1:9/v1\"\n",
        )
        .unwrap();
        let line = |options: &Options, config: &Config| {
            choose_target(options, config, &client, &paths, false)
                .unwrap()
                .1
        };
        let flagged = Options {
            model: Some("hub/small".into()),
            ..Options::default()
        };
        assert_eq!(line(&flagged, &config), "hub/small · from -m");
        assert_eq!(line(&Options::default(), &config), "hub/big · from config");
        config.model = None;
        providers::remember(&paths, "hub/chosen");
        let (target, shown) =
            choose_target(&Options::default(), &config, &client, &paths, false).unwrap();
        assert_eq!(shown, "hub/chosen · chosen with /model");
        assert_eq!(target.model, "chosen");
    }
}
