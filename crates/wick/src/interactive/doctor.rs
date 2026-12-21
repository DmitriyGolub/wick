//! `/doctor`: one line per thing wick depends on, checked in the background: the config, the
//! keys, the model's server, the sandbox, the terminal, git and the version.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::Interface;
use super::host::in_background;
use crate::config::Config;

const TIMEOUT: Duration = Duration::from_secs(5);
const GOOD: &str = "ok  ";
const BAD: &str = "!!  ";

/// What the checks need from the session, copied so they can run on another thread.
struct Subject {
    root: PathBuf,
    base_url: Option<String>,
    api_key: Option<String>,
    sandbox_on: bool,
}

pub fn run(interface: &mut Interface) {
    let endpoint = interface
        .session
        .as_ref()
        .map(|session| session.agent.target.endpoint.clone());
    let sandbox_on = interface
        .session
        .as_ref()
        .is_none_or(|session| session.tools.sandbox.mode != wick_tools::SandboxMode::Off);
    let subject = Subject {
        root: interface.root.clone(),
        base_url: endpoint.as_ref().map(|endpoint| endpoint.base_url.clone()),
        api_key: endpoint.and_then(|endpoint| endpoint.api_key),
        sandbox_on,
    };
    let mut skill_warnings = interface.services.skills.warnings.clone();
    skill_warnings.truncate(3);
    let browser = match crate::browser::doctor_finding(&interface.services.browser) {
        Ok(found) => format!("{GOOD}browser  {found}"),
        Err(missing) => format!("{BAD}browser  {missing}"),
    };
    interface.say("checking…");
    in_background(
        &interface.sender,
        move || checks(&subject),
        move |interface, lines| {
            for line in lines {
                interface.say(&line);
            }
            interface.say(&browser);
            for warning in skill_warnings {
                interface.say(&format!("{BAD}skills: {warning}"));
            }
            interface.finished.push(String::new());
        },
    );
}

fn checks(subject: &Subject) -> Vec<String> {
    let path = crate::paths::Paths::detect().config_file();
    let config = crate::config::load(&path);
    let mut lines = vec![config_line(&config)];
    let config = config.unwrap_or_default();
    lines.push(keys_line(&config));
    lines.push(server_line(subject));
    lines.push(sandbox_line(subject));
    lines.extend(terminal_lines());
    lines.push(git_line(&subject.root));
    lines.push(version_line());
    lines
}

fn mark(good: bool) -> &'static str {
    if good { GOOD } else { BAD }
}

fn config_line(config: &Result<Config, String>) -> String {
    let shown = crate::paths::shown_config_file();
    match config {
        Ok(config) => match config.sandbox().and(config.effort().map(|_| ())) {
            Ok(()) => format!("{GOOD}config   {shown} reads"),
            Err(problem) => format!("{BAD}config   {problem}"),
        },
        Err(problem) => format!("{BAD}config   {problem}"),
    }
}

fn keys_line(config: &Config) -> String {
    let found: Vec<String> = crate::providers::reachable(config)
        .into_iter()
        .filter(|(_, _, key)| key.is_some())
        .map(|(name, _, _)| name)
        .collect();
    if found.is_empty() {
        format!("{GOOD}keys     none; local servers only (wick login PROVIDER adds one)")
    } else {
        format!("{GOOD}keys     {}", found.join(", "))
    }
}

fn server_line(subject: &Subject) -> String {
    let Some(base_url) = &subject.base_url else {
        return format!("{BAD}model    busy; run /doctor between turns");
    };
    let models = format!("{}/models", base_url.trim_end_matches('/'));
    let answered = wick_wire::Client::new()
        .get_text(&models, subject.api_key.as_deref(), TIMEOUT)
        .is_some();
    if answered {
        format!("{GOOD}model    {base_url} answers")
    } else {
        format!("{BAD}model    {base_url} did not answer {models} within 5s")
    }
}

fn sandbox_line(subject: &Subject) -> String {
    if !subject.sandbox_on {
        return format!("{BAD}sandbox  off in the config; commands run with your full rights");
    }
    match wick_tools::probe_sandbox(&subject.root) {
        Ok(()) => format!("{GOOD}sandbox  starts"),
        Err(reason) => format!("{BAD}sandbox  {reason}"),
    }
}

fn terminal_lines() -> Vec<String> {
    let variable = |name: &str| std::env::var(name).unwrap_or_default();
    let program = variable("TERM_PROGRAM");
    let colors = variable("COLORTERM");
    let truecolor = matches!(colors.as_str(), "truecolor" | "24bit");
    let mut lines = vec![format!(
        "{}terminal {} · TERM={} · {}",
        mark(truecolor),
        if program.is_empty() {
            "unknown"
        } else {
            &program
        },
        variable("TERM"),
        if truecolor {
            "true color"
        } else {
            "no COLORTERM=truecolor, colors are approximated"
        }
    )];
    if std::env::var_os("TMUX").is_some() {
        lines.push(format!(
            "{GOOD}tmux     set extended-keys on for Shift+Enter, set-clipboard on for /copy"
        ));
    }
    if let Some(advice) = super::terminal_setup::advice_for(&program) {
        lines.push(format!("{BAD}newline  {advice}"));
    }
    lines
}

fn git_line(root: &Path) -> String {
    let version = command_output("git", &["--version"], root);
    let inside = command_output("git", &["rev-parse", "--is-inside-work-tree"], root);
    match (version, inside.as_deref()) {
        (None, _) => format!("{BAD}git      not found; /diff, /review and /undo need it"),
        (Some(version), Some("true")) => format!("{GOOD}git      {version}, in a repository"),
        (Some(version), _) => format!("{GOOD}git      {version}, not a repository here"),
    }
}

fn version_line() -> String {
    let current = env!("CARGO_PKG_VERSION");
    match crate::update::cached_notice() {
        Some(notice) => format!("{BAD}version  {current}; {notice}"),
        None => format!("{GOOD}version  {current}, the newest known"),
    }
}

fn command_output(program: &str, arguments: &[&str], folder: &Path) -> Option<String> {
    let output = std::process::Command::new(program)
        .args(arguments)
        .current_dir(folder)
        .stdin(std::process::Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_broken_config_and_a_silent_server_are_marked() {
        assert!(config_line(&Err("config.toml: bad".into())).starts_with(BAD));
        let config: Config = toml::from_str("[sandbox]\nmode = \"loose\"\n").unwrap();
        assert!(config_line(&Ok(config)).contains("unknown sandbox mode"));
        assert!(config_line(&Ok(Config::default())).starts_with(GOOD));
        let subject = Subject {
            root: PathBuf::from("."),
            base_url: Some("http://127.0.0.1:9/v1".into()),
            api_key: None,
            sandbox_on: false,
        };
        assert!(server_line(&subject).starts_with(BAD));
        assert!(sandbox_line(&subject).contains("off in the config"));
    }

    #[test]
    fn git_is_found_in_a_repository() {
        let folder = tempfile::tempdir().unwrap();
        assert!(git_line(folder.path()).contains("not a repository"));
    }
}
