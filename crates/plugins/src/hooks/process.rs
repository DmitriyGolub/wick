//! Runs one hook command: event JSON on stdin, stdout and stderr back, killed on timeout.

use std::io::{Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(10);
/// How long output may keep coming after the hook exits, from programs it left running.
const DRAIN: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    TimedOut,
    /// The command did not start or was killed by a signal.
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct Ran {
    pub exit: Exit,
    pub stdout: String,
    pub stderr: String,
}

pub fn run(
    command: &str,
    input: &str,
    project: &Path,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Ran {
    let mut child = match shell(command, project).spawn() {
        Ok(child) => child,
        Err(error) => return failed(format!("cannot start: {error}")),
    };
    if let Some(mut stdin) = child.stdin.take() {
        let input = input.to_owned();
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
    }
    let stdout = child.stdout.take().map(collect);
    let stderr = child.stderr.take().map(collect);
    let exit = wait(&mut child, timeout, cancel);
    Ran {
        exit,
        stdout: joined(stdout),
        stderr: joined(stderr),
    }
}

fn failed(reason: String) -> Ran {
    Ran {
        exit: Exit::Failed(reason),
        stdout: String::new(),
        stderr: String::new(),
    }
}

fn shell(command: &str, project: &Path) -> Command {
    let mut shell = if cfg!(windows) {
        let mut shell = Command::new("powershell");
        shell.args(["-NoProfile", "-Command", command]);
        shell
    } else {
        let mut shell = Command::new("sh");
        shell.args(["-c", command]);
        shell
    };
    shell
        .current_dir(project)
        .env("CLAUDE_PROJECT_DIR", project)
        .env("WICK_PROJECT_DIR", project)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut shell, 0);
    shell
}

fn collect(mut pipe: impl Read + Send + 'static) -> Receiver<String> {
    let (sender, receiver) = channel();
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = pipe.read_to_end(&mut bytes);
        let _ = sender.send(String::from_utf8_lossy(&bytes).into_owned());
    });
    receiver
}

fn joined(reader: Option<Receiver<String>>) -> String {
    reader
        .and_then(|receiver| receiver.recv_timeout(DRAIN).ok())
        .unwrap_or_default()
}

fn wait(child: &mut Child, timeout: Duration, cancel: &AtomicBool) -> Exit {
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return status
                    .code()
                    .map_or_else(|| Exit::Failed("killed by a signal".into()), Exit::Code);
            }
            Ok(None) if cancel.load(Ordering::Relaxed) => {
                kill_group(child);
                return Exit::Failed("stopped by the user".into());
            }
            Ok(None) if started.elapsed() < timeout => std::thread::sleep(POLL),
            Ok(None) => {
                kill_group(child);
                return Exit::TimedOut;
            }
            Err(error) => {
                kill_group(child);
                return Exit::Failed(error.to_string());
            }
        }
    }
}

/// Kills the hook and everything it started, so no pipe stays open behind it.
fn kill_group(child: &mut Child) {
    #[cfg(unix)]
    {
        let group = format!("-{}", child.id());
        let _ = Command::new("kill").args(["-KILL", "--", &group]).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}
