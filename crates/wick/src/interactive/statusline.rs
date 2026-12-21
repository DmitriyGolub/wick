//! `/statusline`: a footer drawn by the user's own command, as in Claude Code. The command gets
//! the same JSON on stdin as Claude Code sends, so an existing script runs unchanged, and the
//! lines it prints take the place of wick's footer.

use std::io::{Read, Write};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::Interface;
use super::host::Message;
use crate::paths::Paths;

/// How long the command may take before it is stopped and its line kept as it was.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
/// Lines of the command's output the footer shows at most.
const MOST_LINES: usize = 4;
/// The least time between two runs while the facts keep changing.
const RUN_EVERY: Duration = Duration::from_millis(300);
/// Runs again after this long even when nothing changed, for clocks, weather and CI states.
const REFRESH_ANYWAY: Duration = Duration::from_secs(30);
const SCRIPT_NAME: &str = "statusline.sh";
const WRITE_PROMPT: &str = "Write a status line script for wick at {path} and make it \
executable. wick runs it after each change with JSON on stdin, the same shape Claude Code \
sends: `model.id`, `model.display_name`, `workspace.current_dir`, `workspace.project_dir`, \
`cwd`, `session_id`, `transcript_path`, `version`, `cost.total_cost_usd`, \
`cost.total_duration_ms`, `context_window.total_input_tokens`, \
`context_window.total_output_tokens`, `context_window.context_window_size`, \
`context_window.used_percentage`, and `wick.mode`. It prints one to four lines, ANSI colors and Unicode symbols allowed; match wick's calm look: \
dim gray separators ` · `, soft green for good, amber for warnings, red only for trouble. \
Read the JSON with jq when it is installed, else with POSIX tools. Keep it fast. What the user \
wants on it: ";

/// The command, its last line and what it was last asked with.
#[derive(Default)]
pub struct StatusLine {
    pub command: Option<String>,
    pub lines: Option<Vec<String>>,
    asked: Option<Value>,
    running: bool,
    last_run: Option<Instant>,
}

impl StatusLine {
    /// The command from `[statusline] command`, else the one `/statusline` saved.
    pub fn load(config: &crate::config::Config) -> Self {
        let command = config
            .statusline
            .command
            .clone()
            .or_else(|| saved(&Paths::detect()))
            .filter(|command| command != "off");
        Self {
            command,
            ..Self::default()
        }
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
            interface.services.statusline = StatusLine::default();
            interface.say("status line off; the usual footer is back");
        }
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
    interface.say(
        "/statusline WHAT TO SHOW has the model write one · /statusline COMMAND runs yours · \
         /statusline claude takes Claude Code's · /statusline off",
    );
}

fn use_command(interface: &mut Interface, paths: &Paths, command: &str) {
    save(paths, command);
    interface.services.statusline = StatusLine {
        command: Some(command.to_owned()),
        ..StatusLine::default()
    };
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
