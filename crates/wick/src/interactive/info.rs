//! `/agents`, `/hooks` and `/privacy`: what the session has set up, printed, nothing changed.

use std::path::{Path, PathBuf};

use wick_plugins::hooks::settings::{EVENTS, HookSettings, read_file};

use super::Interface;
use crate::paths::shown;

const AGENT_FOLDERS: [&str; 2] = [".claude/agents", ".wick/agents"];

/// `/agents`: wick's one kind of subagent, and the agent files of other tools it found.
pub fn agents(interface: &mut Interface) {
    interface.say("agent    the subagent the model starts with the agent tool: same model, tools");
    interface.say("         and permissions, a fresh context, only its answer comes back");
    interface.say("         ask for it: \"use a subagent to find where X is handled\"");
    let files = agent_files(&interface.root, crate::paths::home().as_deref());
    if files.is_empty() {
        interface.say("no agent files in .claude/agents or ~/.claude/agents");
    } else {
        interface.say("agent files found; wick does not load them as types, name one in a task:");
        for file in files {
            interface.say(&format!("  {}", shown(&file)));
        }
    }
    interface.say("/workflows runs several subagents from one Markdown file");
    interface.finished.push(String::new());
}

/// The Markdown files in the project's and the home folder's agent folders.
fn agent_files(root: &Path, home: Option<&Path>) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = AGENT_FOLDERS
        .iter()
        .map(|inside| root.join(inside))
        .collect();
    if let Some(home) = home {
        folders.push(home.join(".claude/agents"));
    }
    let mut files: Vec<PathBuf> = folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder).ok())
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .collect();
    files.sort();
    files
}

/// `/hooks`: every hook command by event, with the file it comes from.
pub fn hooks(interface: &mut Interface) {
    let config = crate::config::load_or_default();
    let mut sources = vec![(
        crate::paths::shown_config_file(),
        config.hooks.events.clone(),
    )];
    let home = crate::paths::home().unwrap_or_default();
    match config.hook_paths(&home) {
        Ok(paths) => {
            for path in paths {
                match read_file(&path) {
                    Ok(settings) => sources.push((shown(&path), settings)),
                    Err(problem) => interface.say(&format!("cannot read {problem}")),
                }
            }
        }
        Err(problem) => interface.say(&problem),
    }
    let lines: Vec<String> = sources
        .iter()
        .flat_map(|(source, settings)| hook_lines(source, settings))
        .collect();
    if lines.is_empty() {
        interface.say(&format!(
            "no hooks; add [[hooks.PreToolUse]] to {} or name a settings file in hook_files",
            crate::paths::shown_config_file()
        ));
    }
    for line in lines {
        interface.say(&line);
    }
    interface.say("hooks never come from a project folder; they run on every start");
    interface.finished.push(String::new());
}

/// One line per command: event, matcher, command, timeout, source; events wick skips marked.
fn hook_lines(source: &str, settings: &HookSettings) -> Vec<String> {
    let mut lines = Vec::new();
    for (event, groups) in settings {
        let skipped = if EVENTS.contains(&event.as_str()) {
            ""
        } else {
            " (wick does not run this event)"
        };
        for group in groups {
            let matcher = if group.matcher.is_empty() {
                "*"
            } else {
                group.matcher.as_str()
            };
            for hook in &group.hooks {
                let timeout = hook
                    .timeout
                    .map_or_else(String::new, |seconds| format!(" · {seconds}s"));
                lines.push(format!(
                    "{event:<18} {matcher:<10} {}{timeout} · {source}{skipped}",
                    hook.command
                ));
            }
        }
    }
    lines
}

/// `/privacy`: what leaves the machine, where it goes, and what stays.
pub fn privacy(interface: &mut Interface) {
    let provider = interface.session.as_ref().map_or_else(
        || "the model's server".to_owned(),
        |session| {
            let endpoint = &session.agent.target.endpoint;
            format!("{} at {}", endpoint.provider, endpoint.base_url)
        },
    );
    let state = shown(&crate::paths::Paths::detect().state);
    let lines = [
        format!("model    {provider}: the system prompt, your rule files, the conversation,"),
        "         tool output and pasted images, with every request".to_owned(),
        "web      the search backend gets the query, a fetched site gets the request".to_owned(),
        "media    the image or video provider gets the prompt and any input picture".to_owned(),
        "updates  api.github.com once a day, no data; WICK_NO_UPDATE_CHECK=1 turns it off"
            .to_owned(),
        "remote   Telegram, only while /remote runs: prompts, answers and tool lines".to_owned(),
        "MCP      servers run on this machine and get the calls the model makes to them".to_owned(),
        format!("local    sessions, history, snapshots and keys stay in {state}"),
        "nothing  no telemetry, no analytics, no crash reports".to_owned(),
    ];
    for line in lines {
        interface.say(&line);
    }
    interface.finished.push(String::new());
}

#[cfg(test)]
mod tests {
    use wick_plugins::hooks::settings::{HookCommand, MatcherGroup};

    use super::*;

    #[test]
    fn hook_lines_name_event_matcher_command_and_source() {
        let command = |text: &str| HookCommand {
            kind: "command".into(),
            command: text.into(),
            timeout: Some(5),
            on_failure: None,
        };
        let mut settings = HookSettings::new();
        settings.insert(
            "PreToolUse".into(),
            vec![MatcherGroup {
                matcher: "Bash".into(),
                hooks: vec![command("./check.sh")],
            }],
        );
        settings.insert(
            "Notification".into(),
            vec![MatcherGroup {
                matcher: String::new(),
                hooks: vec![command("say hi")],
            }],
        );
        let lines = hook_lines("config.toml", &settings);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].starts_with("Notification") && lines[0].contains("not run"));
        assert!(lines[1].contains("Bash") && lines[1].contains("./check.sh · 5s · config.toml"));
    }

    #[test]
    fn agent_files_are_the_markdown_files_of_the_agent_folders() {
        let folder = tempfile::tempdir().unwrap();
        let agents = folder.path().join(".claude/agents");
        std::fs::create_dir_all(&agents).unwrap();
        std::fs::write(agents.join("reviewer.md"), "---\nname: reviewer\n---\n").unwrap();
        std::fs::write(agents.join("notes.txt"), "").unwrap();
        let files = agent_files(folder.path(), None);
        assert_eq!(files, vec![agents.join("reviewer.md")]);
    }
}
