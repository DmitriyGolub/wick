use std::fmt::Write;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::json;
use wick_agent::environment::{Environment, project_rules, system_prompt};
use wick_agent::permissions::{DEFAULT_DENY, Mode, Permissions};
use wick_agent::session::SessionLog;
use wick_agent::{Agent, TurnEnd};
use wick_tools::ToolContext;
use wick_wire::{Client, Usage, WireError};

use crate::cli::Options;
use crate::config::Config;
use crate::paths::{Paths, project_key};
use crate::print::PrintHost;
use crate::{clock, config, providers};

const EXIT_ERROR: u8 = 1;
const EXIT_USAGE: u8 = 2;
const EXIT_CANCELLED: u8 = 130;

pub fn print_mode(options: &Options) -> ExitCode {
    match prepare(options) {
        Ok(mut agent) => {
            let cancel = Arc::clone(&agent.cancel);
            watch_ctrl_c(cancel);
            let tools = ToolContext::new(agent.root.clone(), Paths::detect().spill())
                .with_cancel(Arc::clone(&agent.cancel));
            let mut host = PrintHost::new(tools, options.json);
            let prompt = options.prompt.clone().unwrap_or_default();
            let end = agent.run_turn(&prompt, &mut host);
            report(&end, &agent, options.json)
        }
        Err(message) => {
            eprintln!("wick: {message}");
            ExitCode::from(EXIT_USAGE)
        }
    }
}

pub fn prepare(options: &Options) -> Result<Agent, String> {
    let paths = Paths::detect();
    let config = config::load(&paths.config_file())?;
    let client = Client::new();
    let target = providers::resolve(options.model.as_deref(), &config, &client)?;
    let root = std::env::current_dir().map_err(|error| format!("no working folder: {error}"))?;
    let permissions = permissions(options, &config)?;
    let environment = environment(root.clone());
    let session = open_session(&root, &target.model)?;
    Ok(Agent {
        client,
        system: system_prompt(&environment, &project_rules(&root)),
        tools: wick_tools::specs(),
        target,
        permissions,
        root,
        history: Vec::new(),
        session: Some(session),
        cancel: Arc::new(AtomicBool::new(false)),
        usage: Usage::default(),
    })
}

fn open_session(root: &std::path::Path, model: &str) -> Result<SessionLog, String> {
    SessionLog::create(
        &Paths::detect().sessions(&project_key(root)),
        &clock::session_id(),
        json!({"cwd": root, "wick": env!("CARGO_PKG_VERSION"), "model": model}),
    )
    .map_err(|error| format!("cannot create the session file: {error}"))
}

/// Forgets the conversation and starts a new session file, keeping model and rules.
pub fn restart(agent: &mut Agent) {
    agent.history.clear();
    agent.usage = Usage::default();
    agent.session = open_session(&agent.root, &agent.target.model).ok();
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

const GIT_STATUS_LINES: usize = 20;
const GIT_COMMITS: &str = "-5";

fn git_output(root: &std::path::Path, arguments: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(arguments)
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned()
    })
}

/// Branch, changed files and the last commits, cut so a dirty repository can't flood the prompt.
fn git_summary(root: &std::path::Path) -> String {
    let Some(status) = git_output(root, &["status", "--short", "--branch"]) else {
        return String::new();
    };
    let lines: Vec<&str> = status.lines().collect();
    let mut summary = lines
        .iter()
        .take(GIT_STATUS_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if lines.len() > GIT_STATUS_LINES {
        let _ = write!(
            summary,
            "\n... {} more changed files",
            lines.len() - GIT_STATUS_LINES
        );
    }
    if let Some(log) =
        git_output(root, &["log", "--oneline", GIT_COMMITS]).filter(|log| !log.is_empty())
    {
        let _ = write!(summary, "\nrecent commits:\n{log}");
    }
    summary
}

fn environment(root: PathBuf) -> Environment {
    let shell = std::env::var("SHELL")
        .ok()
        .and_then(|path| path.rsplit('/').next().map(str::to_owned));
    Environment {
        git: git_summary(&root),
        root,
        operating_system: std::env::consts::OS.into(),
        shell: shell.unwrap_or_else(|| {
            if cfg!(windows) {
                "powershell".into()
            } else {
                "sh".into()
            }
        }),
        date: clock::today(),
    }
}

/// First Ctrl+C cancels the turn, the second one leaves at once.
fn watch_ctrl_c(cancel: Arc<AtomicBool>) {
    let presses = AtomicUsize::new(0);
    let _ = ctrlc::set_handler(move || {
        cancel.store(true, Ordering::Relaxed);
        if presses.fetch_add(1, Ordering::Relaxed) > 0 {
            std::process::exit(i32::from(EXIT_CANCELLED));
        }
        eprintln!("\n  cancelling… press Ctrl+C again to quit");
    });
}

fn report(end: &TurnEnd, agent: &Agent, json: bool) -> ExitCode {
    let (code, answer, error) = match end {
        TurnEnd::Answered { text } => (0, text.clone(), None),
        TurnEnd::Cancelled => (EXIT_CANCELLED, String::new(), Some("cancelled".to_owned())),
        TurnEnd::StepLimit => (
            EXIT_ERROR,
            String::new(),
            Some("stopped after too many steps".to_owned()),
        ),
        TurnEnd::Failed(WireError::Permanent { message, hint }) => (
            EXIT_ERROR,
            String::new(),
            Some(format!("{message}\n  {hint}")),
        ),
        TurnEnd::Failed(WireError::Transient { message, .. }) => (
            EXIT_ERROR,
            String::new(),
            Some(format!("{message}\n  gave up after retries")),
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
            json!({"answer": answer, "error": error, "exit": code, "usage": usage, "session": session})
        );
    } else if let Some(error) = &error {
        eprintln!("wick: {error}");
    }
    ExitCode::from(code)
}
