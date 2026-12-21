//! Programs wick starts: the shell a command runs in, kept away from wick's keys, and stopped
//! together with everything it started.

use std::process::{Child, Command};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long a stopped group has to finish after SIGTERM before SIGKILL.
const STOP_GRACE: Duration = Duration::from_secs(1);
const STOP_POLL: Duration = Duration::from_millis(25);

/// Process groups of the commands and jobs that run now, for `stop_all`.
static GROUPS: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// `sh -c`, or `powershell -Command` on Windows, with the login PATH when wick's is thin.
pub fn shell(script: &str) -> Command {
    if cfg!(windows) {
        let mut shell = Command::new("powershell");
        shell.args(["-NoProfile", "-Command", script]);
        shell
    } else {
        let mut shell = Command::new("sh");
        shell.args(["-c", script]);
        crate::login_path::use_login_path(&mut shell);
        shell
    }
}

/// Commands run without a terminal to type in, so git fails at once instead of waiting for a
/// password nobody can enter.
pub fn without_prompts(command: &mut Command) {
    command.env("GIT_TERMINAL_PROMPT", "0");
}

const SECRET_SUFFIXES: &[&str] = &[
    "_API_KEY",
    "_ACCESS_KEY",
    "_TOKEN",
    "_SECRET",
    "_PASSWORD",
    "_CREDENTIALS",
];

/// Keeps wick's own keys away from the shell commands it starts. Variables set on `command`
/// after this call still reach it.
pub fn remove_secrets(command: &mut Command) {
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_ascii_uppercase();
        if SECRET_SUFFIXES.iter().any(|suffix| upper.ends_with(suffix)) {
            command.env_remove(name);
        }
    }
}

/// Starts `command` in a process group of its own, which `stop_all` ends if wick leaves first.
pub fn spawn_group(command: &mut Command) -> std::io::Result<Child> {
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(command, 0);
    let child = command.spawn()?;
    if let Ok(mut groups) = GROUPS.lock() {
        groups.push(child.id());
    }
    Ok(child)
}

/// Kills the program and, on Unix, its whole process group, so no pipe stays open behind it.
pub fn kill_group(child: &mut Child) {
    signal(&[child.id()], "KILL");
    let _ = child.kill();
    let _ = child.wait();
    forget(child.id());
}

/// Asks the program and its group to end with SIGTERM, gives them a second, then kills what is
/// left; the program is reaped.
pub fn stop_group(child: &mut Child) {
    let group = child.id();
    stop_groups(&[group], || {
        let _ = child.try_wait();
    });
    let _ = child.kill();
    let _ = child.wait();
    forget(group);
}

/// Ends what a program left running in its group after it exited; true when there was anything.
pub fn stop_leftovers(child: &Child) -> bool {
    let group = child.id();
    let left = alive(group);
    if left {
        stop_groups(&[group], || {});
    }
    forget(group);
    left
}

/// Stops every group wick started that still runs: on the way out, and on SIGTERM or SIGHUP.
pub fn stop_all() {
    let groups = GROUPS
        .lock()
        .map_or_else(|_| Vec::new(), |mut groups| std::mem::take(&mut *groups));
    stop_groups(&groups, || {});
}

/// SIGTERM to each group still alive, then SIGKILL to those alive after `STOP_GRACE`. `reap`
/// runs while waiting, so an exited program the caller owns stops counting as alive.
pub fn stop_groups(groups: &[u32], mut reap: impl FnMut()) {
    let mut living: Vec<u32> = groups
        .iter()
        .copied()
        .filter(|group| alive(*group))
        .collect();
    if living.is_empty() {
        return;
    }
    signal(&living, "TERM");
    let started = Instant::now();
    while started.elapsed() < STOP_GRACE {
        std::thread::sleep(STOP_POLL);
        reap();
        living.retain(|group| alive(*group));
        if living.is_empty() {
            return;
        }
    }
    signal(&living, "KILL");
}

fn forget(group: u32) {
    if let Ok(mut groups) = GROUPS.lock() {
        groups.retain(|known| *known != group);
    }
}

#[cfg(unix)]
fn signal(groups: &[u32], name: &str) {
    if groups.is_empty() {
        return;
    }
    let targets: Vec<String> = groups.iter().map(|group| format!("-{group}")).collect();
    let _ = Command::new("kill")
        .arg(format!("-{name}"))
        .arg("--")
        .args(&targets)
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(unix))]
fn signal(_groups: &[u32], _name: &str) {}

#[cfg(unix)]
fn alive(group: u32) -> bool {
    Command::new("kill")
        .args(["-0", "--", &format!("-{group}")])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(unix))]
fn alive(_group: u32) -> bool {
    false
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn trapping(script: &str) -> std::io::Result<Child> {
        let mut command = shell(script);
        command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null());
        spawn_group(&mut command)
    }

    #[test]
    fn a_stopped_group_gets_sigterm_first_and_can_clean_up() {
        let directory = tempfile::tempdir().unwrap();
        let marker = directory.path().join("cleaned");
        let script = format!(
            "trap 'touch {}; exit 0' TERM; sleep 30 & wait",
            marker.display()
        );
        let mut child = trapping(&script).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let started = Instant::now();
        stop_group(&mut child);
        assert!(marker.exists());
        assert!(started.elapsed() < STOP_GRACE + Duration::from_millis(500));
        assert!(gone_soon(child.id()));
    }

    #[test]
    fn a_group_that_ignores_sigterm_is_killed_after_the_grace() {
        let mut child = trapping("trap '' TERM; while :; do sleep 0.05; done").unwrap();
        std::thread::sleep(Duration::from_millis(200));
        stop_group(&mut child);
        assert!(gone_soon(child.id()));
    }

    fn gone_soon(group: u32) -> bool {
        (0..40).any(|_| {
            std::thread::sleep(STOP_POLL);
            !alive(group)
        })
    }

    #[test]
    fn groups_are_listed_while_they_run_and_stopped_together() {
        let mut first = trapping("sleep 30").unwrap();
        let mut second = trapping("sleep 30 & sleep 30").unwrap();
        let groups = [first.id(), second.id()];
        let listed = GROUPS.lock().unwrap().clone();
        assert!(groups.iter().all(|group| listed.contains(group)));
        stop_groups(&groups, || {
            let _ = first.try_wait();
            let _ = second.try_wait();
        });
        assert!(groups.iter().all(|group| gone_soon(*group)));
        stop_group(&mut first);
        stop_group(&mut second);
        let listed = GROUPS.lock().unwrap().clone();
        assert!(groups.iter().all(|group| !listed.contains(group)));
    }
}
