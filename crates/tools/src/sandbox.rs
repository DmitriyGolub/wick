//! Keeps `bash` commands inside the project: Seatbelt on macOS, bubblewrap on Linux, nothing on
//! other systems yet.

#[cfg(any(target_os = "linux", test))]
mod bubblewrap;
#[cfg(any(target_os = "macos", test))]
mod seatbelt;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::ToolContext;

/// Error text that a blocked write or a cut network leaves in the output.
const BLOCKED_SIGNS: &[&str] = &[
    "operation not permitted",
    "read-only file system",
    "network is unreachable",
    "could not resolve host",
    "temporary failure in name resolution",
    "nodename nor servname",
    "abort trap",
];

/// The words of the advice after a sandboxed program crashed; the agent looks for them to run
/// the program outside the sandbox next time.
pub const CRASHED_IN_SANDBOX: &str = "crashed inside the sandbox";

#[cfg(target_os = "linux")]
const BUS_ERROR: i32 = 7;
#[cfg(not(target_os = "linux"))]
const BUS_ERROR: i32 = 10;

/// Signals that mean a program crashed rather than was stopped. Programs that need services the
/// sandbox closes, such as browsers and app bundles on macOS, abort instead of failing cleanly.
const CRASH_SIGNALS: &[(i32, &str)] = &[
    (4, "SIGILL"),
    (5, "SIGTRAP"),
    (6, "SIGABRT"),
    (8, "SIGFPE"),
    (BUS_ERROR, "SIGBUS"),
    (11, "SIGSEGV"),
];

/// Paths inside the project that stay closed even when the project is open for writing: a
/// hook, a config line, an MCP server or a skill written here would later run outside the
/// sandbox.
const PROTECTED: &[&str] = &[
    ".git/hooks",
    ".git/config",
    ".mcp.json",
    ".wick",
    ".agents",
    ".claude",
    ".codex",
];

static NOTICE_GIVEN: AtomicBool = AtomicBool::new(false);

/// What a sandboxed command may change. Names follow Codex.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SandboxMode {
    /// Reads everywhere, writes nowhere.
    ReadOnly,
    /// Reads everywhere, writes in the project and the temporary folders.
    #[default]
    WorkspaceWrite,
    /// No sandbox: commands run with the user's full rights.
    Off,
}

impl SandboxMode {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "read-only" => Some(Self::ReadOnly),
            "workspace-write" => Some(Self::WorkspaceWrite),
            "off" | "danger-full-access" => Some(Self::Off),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sandbox {
    pub mode: SandboxMode,
    pub network: bool,
    /// Commands that get the network inside the sandbox when every part of a command is one.
    pub network_commands: Arc<[String]>,
    /// Caches under the home folder that stay writable, relative to it.
    pub tool_caches: Arc<[String]>,
}

/// Folders a sandboxed command may write to, and paths inside them it may not.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Grants {
    writable: Vec<PathBuf>,
    protected: Vec<PathBuf>,
}

pub(crate) enum Confinement {
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "linux")),
        expect(dead_code, reason = "this system has no sandbox yet")
    )]
    Sandboxed,
    Off,
    Unavailable(String),
}

pub(crate) struct Launch {
    pub command: Command,
    pub confinement: Confinement,
}

/// The shell for `script`, inside the sandbox unless it is off or the user approved a run
/// without it.
pub(crate) fn launch(script: &str, cwd: &Path, context: &ToolContext, escalated: bool) -> Launch {
    if escalated || context.sandbox.mode == SandboxMode::Off {
        return Launch {
            command: crate::shell(script),
            confinement: Confinement::Off,
        };
    }
    let mut grants = grants(&context.sandbox, &context.root, &context.spill_dir);
    if context.sandbox.mode == SandboxMode::WorkspaceWrite {
        grants
            .writable
            .extend(existing(&context.added_directories()));
    }
    let network = context.sandbox.network || reaches_out(script, &context.sandbox.network_commands);
    confined(script, cwd, &grants, network)
}

/// True when every part of `script` is one of the network commands.
fn reaches_out(script: &str, network_commands: &[String]) -> bool {
    let parts: Vec<&str> = script
        .split(['|', ';', '&', '\n'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    !parts.is_empty()
        && !script.contains("$(")
        && !script.contains('`')
        && parts.iter().all(|part| {
            network_commands
                .iter()
                .any(|command| *part == *command || part.starts_with(&format!("{command} ")))
        })
}

#[cfg(test)]
mod network_tests {
    fn reaches_out(script: &str) -> bool {
        let commands = ["gh", "git fetch", "git pull", "npm install"].map(String::from);
        super::reaches_out(script, &commands)
    }

    #[test]
    fn only_network_commands_get_the_network() {
        assert!(reaches_out("gh pr view 12 --comments"));
        assert!(reaches_out("git fetch origin && git pull --rebase"));
        assert!(reaches_out("npm install"));
        assert!(!reaches_out("npm install && npm test"));
        assert!(!reaches_out("curl https://example.com"));
        assert!(!reaches_out("gh pr view $(cat secret)"));
        assert!(!reaches_out("python3 -c 'import urllib'"));
    }
}

/// Starts `true` in the sandbox, for `/doctor`: why it cannot start when it cannot.
pub fn probe(root: &Path) -> Result<(), String> {
    let mut launch = confined("true", root, &Grants::default(), false);
    if let Confinement::Unavailable(reason) = launch.confinement {
        return Err(reason);
    }
    let status = launch
        .command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|error| format!("the sandbox did not start: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("the sandbox did not start: {status}"))
    }
}

#[cfg(target_os = "macos")]
fn confined(script: &str, _cwd: &Path, grants: &Grants, network: bool) -> Launch {
    if !Path::new(seatbelt::PROGRAM).exists() {
        return Launch {
            command: crate::shell(script),
            confinement: Confinement::Unavailable(format!("{} is missing", seatbelt::PROGRAM)),
        };
    }
    Launch {
        command: seatbelt::command(script, grants, network),
        confinement: Confinement::Sandboxed,
    }
}

#[cfg(target_os = "linux")]
fn confined(script: &str, cwd: &Path, grants: &Grants, network: bool) -> Launch {
    match bubblewrap::available() {
        Ok(program) => {
            let mut command = Command::new(program);
            command.args(bubblewrap::arguments(grants, network, cwd, script));
            Launch {
                command,
                confinement: Confinement::Sandboxed,
            }
        }
        Err(reason) => Launch {
            command: crate::shell(script),
            confinement: Confinement::Unavailable(reason),
        },
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn confined(script: &str, _cwd: &Path, _grants: &Grants, _network: bool) -> Launch {
    Launch {
        command: crate::shell(script),
        confinement: Confinement::Unavailable("there is no sandbox for this system yet".into()),
    }
}

/// A line for the first command that ran without the sandbox it should have had.
pub(crate) fn notice(confinement: &Confinement) -> Option<String> {
    match confinement {
        Confinement::Unavailable(reason) if !NOTICE_GIVEN.swap(true, Ordering::Relaxed) => Some(
            format!("sandbox: off, {reason}; commands run with the user's full rights\n"),
        ),
        _ => None,
    }
}

/// Why the sandbox probably stopped a command: the line of its output that shows it, and what
/// the sandbox allows; `None` when the output carries no hint from `blocked_hint`.
pub fn blocked_reason(output: &str) -> Option<String> {
    let hint = output
        .lines()
        .find(|line| line.starts_with("sandbox: this may have been blocked"))?;
    let allowed = hint
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map_or("", |(inside, _)| inside);
    let blocked = output.lines().find(|line| {
        let lowered = line.to_lowercase();
        BLOCKED_SIGNS.iter().any(|sign| lowered.contains(sign))
    });
    Some(match blocked {
        Some(line) => format!("{} · the sandbox allows {allowed}", line.trim()),
        None => format!("the sandbox allows {allowed}"),
    })
}

/// The name of `signal` when it means a crash.
pub(crate) fn crash_signal(signal: i32) -> Option<&'static str> {
    CRASH_SIGNALS
        .iter()
        .find(|(number, _)| *number == signal)
        .map(|(_, name)| *name)
}

/// The signal that ended a process, on systems that have signals.
pub(crate) fn signal_of(status: std::process::ExitStatus) -> Option<i32> {
    #[cfg(unix)]
    {
        std::os::unix::process::ExitStatusExt::signal(&status)
    }
    #[cfg(not(unix))]
    {
        let _ = status;
        None
    }
}

/// Advice for the model when a sandboxed command failed the way a sandbox makes it fail: an
/// error a blocked write or network leaves, or a crash signal, named in `crash`.
pub(crate) fn blocked_hint(output: &str, sandbox: &Sandbox, crash: Option<&str>) -> Option<String> {
    let lowered = output.to_lowercase();
    if crash.is_none() && !BLOCKED_SIGNS.iter().any(|sign| lowered.contains(sign)) {
        return None;
    }
    let writes = match sandbox.mode {
        SandboxMode::ReadOnly => "no writes",
        _ => "writes only in the project and temporary folders",
    };
    let network = if sandbox.network {
        ""
    } else {
        ", no network beyond this machine"
    };
    let Some(signal) = crash else {
        return Some(format!(
            "sandbox: this may have been blocked by the sandbox ({writes}{network}). If the \
             command needs more, call bash again with \"unsandboxed\": true; the user will be \
             asked to approve."
        ));
    };
    Some(format!(
        "sandbox: this may have been blocked by the sandbox ({writes}{network}). The program \
         {CRASHED_IN_SANDBOX} ({signal}), as browsers and app bundles do. Call bash again with \
         \"unsandboxed\": true; the user will be asked to approve, and later calls of this \
         program ask to leave the sandbox from the start."
    ))
}

fn grants(sandbox: &Sandbox, root: &Path, spill: &Path) -> Grants {
    if sandbox.mode != SandboxMode::WorkspaceWrite {
        return Grants::default();
    }
    let _ = std::fs::create_dir_all(spill);
    let temporary = std::env::temp_dir();
    let mut candidates = vec![
        root.to_path_buf(),
        spill.to_path_buf(),
        PathBuf::from("/tmp"),
    ];
    candidates.extend(user_cache(&temporary));
    candidates.push(temporary);
    if let Some(home) = std::env::var_os("HOME") {
        candidates.extend(cache_folders(sandbox, Path::new(&home)));
    }
    Grants {
        writable: existing(&candidates),
        protected: protected(root),
    }
}

/// Seatbelt closes a path that does not exist yet, so nothing can create it; bubblewrap can
/// only bind what exists.
fn protected(root: &Path) -> Vec<PathBuf> {
    if !cfg!(target_os = "macos") {
        let paths: Vec<PathBuf> = PROTECTED.iter().map(|name| root.join(name)).collect();
        return existing(&paths);
    }
    let Ok(real_root) = root.canonicalize() else {
        return Vec::new();
    };
    PROTECTED
        .iter()
        .map(|name| {
            real_root
                .join(name)
                .canonicalize()
                .unwrap_or_else(|_| real_root.join(name))
        })
        .collect()
}

fn cache_folders(sandbox: &Sandbox, home: &Path) -> Vec<PathBuf> {
    sandbox
        .tool_caches
        .iter()
        .map(|cache| home.join(cache))
        .collect()
}

/// On macOS `TMPDIR` is `/var/folders/…/T`, and compilers keep caches in the `C` next to it.
fn user_cache(temporary: &Path) -> Option<PathBuf> {
    let parent = temporary.parent()?;
    (temporary.file_name()? == "T").then(|| parent.join("C"))
}

/// The real paths behind `paths`, so `/tmp` becomes `/private/tmp` on macOS; missing ones drop.
fn existing(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    for path in paths {
        if let Ok(real) = path.canonicalize()
            && !found.contains(&real)
        {
            found.push(real);
        }
    }
    found
}

#[cfg(test)]
mod tests;
