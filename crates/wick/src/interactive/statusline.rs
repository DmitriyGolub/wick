//! `/statusline`: a footer drawn by the user's own command, as in Claude Code. The command gets
//! the same JSON on stdin as Claude Code sends, so an existing script runs unchanged, and the
//! lines it prints take the place of wick's footer.

use std::io::{Read, Write};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::Interface;
use super::completion::Choice;
use super::footer::{DEFAULT_ITEMS, ITEMS};
use super::host::Message;
use crate::paths::Paths;

/// How long the command may take before it is stopped and its line kept as it was. It runs
/// on its own thread, so waiting never holds the screen; a cold PowerShell alone can take two
/// seconds to start on Windows.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
/// Lines of the command's output the footer shows at most.
const MOST_LINES: usize = 4;
/// The least time between two runs while the facts keep changing.
const RUN_EVERY: Duration = Duration::from_millis(300);
/// Runs again after this long even when nothing changed, for clocks, weather and CI states.
const REFRESH_ANYWAY: Duration = Duration::from_secs(30);
/// How often the branch is read again while the footer shows it.
const BRANCH_EVERY: Duration = Duration::from_secs(5);
const SCRIPT_NAME: &str = "statusline.sh";
const WRITE_PROMPT: &str = "Write a status line script for wick at {path} and make it \
executable. wick runs it after each change with JSON on stdin, the same shape Claude Code \
sends: `model.id`, `model.display_name`, `workspace.current_dir`, `workspace.project_dir`, \
`cwd`, `session_id`, `transcript_path`, `version`, `cost.total_cost_usd`, \
`cost.today_usd`, `cost.total_duration_ms`, `context_window.total_input_tokens`, \
`context_window.total_output_tokens`, `context_window.context_window_size`, \
`context_window.used_percentage`, and `wick.mode`. It prints one to four lines, ANSI colors and Unicode symbols allowed; match wick's calm look: \
dim gray separators ` · `, soft green for good, amber for warnings, red only for trouble. \
Read the JSON with jq when it is installed, else with POSIX tools. Keep it fast. What the user \
wants on it: ";

/// The command, its last line and what it was last asked with, and the items of wick's own
/// footer.
#[derive(Default)]
pub struct StatusLine {
    pub command: Option<String>,
    pub lines: Option<Vec<String>>,
    asked: Option<Value>,
    running: bool,
    last_run: Option<Instant>,
    pub items: Vec<String>,
    pub branch: Option<String>,
    branch_read: Option<Instant>,
}

impl StatusLine {
    /// The command from `[statusline] command`, else the one `/statusline` saved, and the items
    /// from `[statusline] items`.
    pub fn load(config: &crate::config::Config) -> Self {
        let command = config
            .statusline
            .command
            .clone()
            .or_else(|| saved(&Paths::detect()))
            .filter(|command| command != "off");
        let items = config.statusline.items.clone().unwrap_or_else(|| {
            DEFAULT_ITEMS
                .iter()
                .map(|item| (*item).to_owned())
                .collect()
        });
        Self {
            command,
            items,
            ..Self::default()
        }
    }

    /// Another command, or none; the items stay.
    fn replace_command(&mut self, command: Option<String>) {
        *self = Self {
            command,
            items: std::mem::take(&mut self.items),
            ..Self::default()
        };
    }
}

/// `/statusline`, `/statusline off`, `/statusline claude`, `/statusline COMMAND` or
/// `/statusline WHAT TO SHOW`, which has the model write a script.
pub fn command(interface: &mut Interface, wanted: Option<&str>) {
    let paths = Paths::detect();
    match wanted.map(str::trim) {
        None | Some("") => describe(interface),
        Some("off") => {
            save(&paths, "off");
            interface.services.statusline.replace_command(None);
            interface.say("status line off; the usual footer is back");
        }
        Some(text) if text == "items" || text.starts_with("items ") => {
            set_items(
                interface,
                text.trim_start_matches("items").split_whitespace(),
            );
        }
        Some(item) if ITEMS.iter().any(|(name, _)| *name == item) => toggle(interface, item),
        Some("claude") => match claude_command() {
            Some(found) => use_command(interface, &paths, &found),
            None => interface.say("~/.claude/settings.json has no statusLine command"),
        },
        Some(text) if looks_like_command(text) => use_command(interface, &paths, text),
        Some(text) => {
            let script = paths.config_file().with_file_name(SCRIPT_NAME);
            let shown = script.display().to_string();
            use_command(interface, &paths, &shown);
            let prompt = format!("{}{text}", WRITE_PROMPT.replace("{path}", &shown));
            interface.send(&format!("/statusline {text}"), Some(prompt));
        }
    }
}

fn describe(interface: &mut Interface) {
    let current = interface
        .services
        .statusline
        .command
        .clone()
        .unwrap_or_else(|| "none, wick's own footer".into());
    interface.say(&format!("status line: {current}"));
    interface.say(&format!(
        "footer items: {} · /statusline ITEM shows or hides one, /statusline items A B … sets them",
        interface.services.statusline.items.join(" ")
    ));
    interface.say(
        "/statusline WHAT TO SHOW has the model write one · /statusline COMMAND runs yours · \
         /statusline claude takes Claude Code's · /statusline off",
    );
}

/// The list after `/statusline `: the footer's items, a check on those shown.
pub fn open_list(interface: &mut Interface) {
    let shown = &interface.services.statusline.items;
    let mut choices: Vec<Choice> = ITEMS
        .iter()
        .map(|(name, what)| Choice {
            name: (*name).to_owned(),
            hint: format!(
                "{} {what}",
                if shown.iter().any(|item| item == name) {
                    "✓"
                } else {
                    " "
                }
            ),
        })
        .collect();
    for (name, hint) in [
        ("claude", "  run Claude Code's status line command"),
        ("off", "  no command, wick's own footer"),
    ] {
        choices.push(Choice::new(name, hint));
    }
    let first_hidden = choices
        .iter()
        .position(|choice| !choice.hint.starts_with('✓'))
        .unwrap_or(0);
    interface.open_choices("/statusline", choices);
    interface.completion.reopened_at = Some(first_hidden);
}

/// Shows or hides one item, saves the list and keeps the list open on it.
fn toggle(interface: &mut Interface, item: &str) {
    let mut items = interface.services.statusline.items.clone();
    if items.iter().any(|shown| shown == item) {
        items.retain(|shown| shown != item);
    } else {
        let order = |name: &String| ITEMS.iter().position(|(known, _)| known == name);
        items.push(item.to_owned());
        items.sort_by_key(order);
    }
    store_items(interface, items);
    if let Some(index) = ITEMS.iter().position(|(name, _)| *name == item) {
        interface.reopen_list("/statusline ", open_list, index);
    }
}

fn set_items<'text>(interface: &mut Interface, wanted: impl Iterator<Item = &'text str>) {
    let wanted: Vec<String> = wanted.map(str::to_owned).collect();
    if wanted.is_empty() {
        describe(interface);
        return;
    }
    if let Some(unknown) = wanted
        .iter()
        .find(|item| !ITEMS.iter().any(|(name, _)| name == item))
    {
        let known: Vec<&str> = ITEMS.iter().map(|(name, _)| *name).collect();
        interface.say(&format!("unknown item {unknown}; use {}", known.join(", ")));
        return;
    }
    store_items(interface, wanted);
}

fn store_items(interface: &mut Interface, items: Vec<String>) {
    let file = Paths::detect().config_file();
    let value = crate::config::edit::string_list(&items);
    let saved = crate::config::edit::write(&file, "statusline", "items", Some(&value));
    let line = &mut interface.services.statusline;
    line.items = items;
    line.branch_read = None;
    let note = match (&line.command, saved) {
        (_, Err(error)) => error,
        (Some(command), Ok(())) => {
            format!("saved; {command} draws the footer until /statusline off")
        }
        (None, Ok(())) => "saved".to_owned(),
    };
    let shown = interface.services.statusline.items.join(" · ");
    interface.say(&format!("footer: {shown} · {note}"));
}

/// Reads the git branch now and then while the footer shows it.
fn refresh_branch(interface: &mut Interface) {
    let line = &mut interface.services.statusline;
    if !line.items.iter().any(|item| item == "branch")
        || line
            .branch_read
            .is_some_and(|at| at.elapsed() < BRANCH_EVERY)
    {
        return;
    }
    line.branch_read = Some(Instant::now());
    line.branch = crate::welcome::git_branch(&interface.root);
}

fn use_command(interface: &mut Interface, paths: &Paths, command: &str) {
    save(paths, command);
    interface
        .services
        .statusline
        .replace_command(Some(command.to_owned()));
    interface.say(&format!("status line: {command}"));
}

/// A path or a command line rather than words about what to show.
fn looks_like_command(text: &str) -> bool {
    let first = text.split_whitespace().next().unwrap_or_default();
    first.starts_with('/')
        || first.starts_with("~/")
        || first.starts_with("./")
        || text.contains('|')
}

/// Runs the command in the background when the facts it shows have changed.
pub fn refresh(interface: &mut Interface) {
    refresh_branch(interface);
    let line = &interface.services.statusline;
    let Some(command) = line.command.clone() else {
        return;
    };
    if line.running || line.last_run.is_some_and(|at| at.elapsed() < RUN_EVERY) {
        return;
    }
    let input = facts(interface);
    let stale = line.last_run.is_none_or(|at| at.elapsed() > REFRESH_ANYWAY);
    if !stale && interface.services.statusline.asked.as_ref() == Some(&input) {
        return;
    }
    let line = &mut interface.services.statusline;
    line.asked = Some(input.clone());
    line.running = true;
    line.last_run = Some(Instant::now());
    let sender = interface.sender.clone();
    std::thread::spawn(move || {
        let text = run(&command, &input);
        let _ = sender.send(Message::StatusLine(text));
    });
}

/// The command's answer arrived; an empty or failed run keeps the last line.
pub fn answered(interface: &mut Interface, lines: Option<Vec<String>>) {
    let line = &mut interface.services.statusline;
    line.running = false;
    if lines.is_some() {
        line.lines = lines;
    }
}

/// What the line may show, in Claude Code's shape with wick's mode added.
fn facts(interface: &Interface) -> Value {
    let root = interface.root.display().to_string();
    let (session_id, transcript) = interface
        .session
        .as_ref()
        .and_then(|session| session.agent.session.as_ref())
        .map_or_else(Default::default, |log| {
            let id = log
                .path
                .file_stem()
                .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
            (id, log.path.display().to_string())
        });
    let window = interface.model.window.unwrap_or(0);
    let used = if window > 0 {
        interface.meter.context as f64 * 100.0 / window as f64
    } else {
        0.0
    };
    json!({
        "hook_event_name": "Status",
        "session_id": session_id,
        "transcript_path": transcript,
        "cwd": root,
        "version": env!("CARGO_PKG_VERSION"),
        "model": {"id": interface.model.name, "display_name": interface.model.name},
        "workspace": {"current_dir": root, "project_dir": root},
        "cost": {
            "total_cost_usd": interface.meter.spend.dollars,
            "today_usd": interface.spending.today().dollars,
            "total_duration_ms": interface.meter.opened.elapsed().as_millis() / 60_000 * 60_000,
        },
        "context_window": {
            "total_input_tokens": interface.meter.usage.input + interface.meter.usage.cache_read,
            "total_output_tokens": interface.meter.usage.output,
            "context_window_size": window,
            "used_percentage": used.round(),
        },
        "wick": {"mode": interface.modes.current},
    })
}

/// The lines the command prints, or nothing when it fails, prints nothing or takes too long.
fn run(command: &str, input: &Value) -> Option<Vec<String>> {
    let mut child = wick_tools::shell(command)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.to_string().as_bytes());
    }
    let started = Instant::now();
    while child.try_wait().ok()?.is_none() {
        if started.elapsed() > COMMAND_TIMEOUT {
            wick_tools::kill_group(&mut child);
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut output = String::new();
    child.stdout.take()?.read_to_string(&mut output).ok()?;
    let lines: Vec<String> = output
        .lines()
        .map(|line| line.trim_end().to_owned())
        .take(MOST_LINES)
        .collect();
    lines.iter().any(|line| !line.is_empty()).then_some(lines)
}

/// Claude Code's `statusLine.command` from `~/.claude/settings.json`.
fn claude_command() -> Option<String> {
    let file = crate::paths::home()?.join(".claude/settings.json");
    let settings: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    settings["statusLine"]["command"]
        .as_str()
        .map(str::to_owned)
}

fn saved(paths: &Paths) -> Option<String> {
    let text = std::fs::read_to_string(paths.statusline()).ok()?;
    Some(text.trim().to_owned()).filter(|command| !command.is_empty())
}

fn save(paths: &Paths, command: &str) {
    let file = paths.statusline();
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(file, format!("{command}\n"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_pipes_are_commands_and_words_are_wishes() {
        assert!(looks_like_command("~/.claude/statusline.sh"));
        assert!(looks_like_command("/usr/local/bin/line --short"));
        assert!(looks_like_command("jq -r .model.id | tr a-z A-Z"));
        assert!(!looks_like_command("model, branch and cost in color"));
    }

    #[test]
    fn the_lines_of_the_command_are_the_status_line() {
        let input = json!({"model": {"display_name": "qwen"}});
        let command = if cfg!(windows) {
            "$input | Out-Null; 'line one'; 'line two'"
        } else {
            "cat >/dev/null; printf 'line one\\nline two\\n'"
        };
        assert_eq!(
            run(command, &input),
            Some(vec!["line one".to_owned(), "line two".to_owned()])
        );
        assert_eq!(run("exit 3", &input), None);
    }
}
