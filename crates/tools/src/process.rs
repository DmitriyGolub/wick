//! Programs wick starts: the shell a command runs in, kept away from wick's keys, and stopped
//! together with everything it started.

use std::process::{Child, Command};

/// `sh -c`, or `powershell -Command` on Windows.
pub fn shell(script: &str) -> Command {
    if cfg!(windows) {
        let mut shell = Command::new("powershell");
        shell.args(["-NoProfile", "-Command", script]);
        shell
    } else {
        let mut shell = Command::new("sh");
        shell.args(["-c", script]);
        shell
    }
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
pub(crate) fn remove_secrets(command: &mut Command) {
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_ascii_uppercase();
        if SECRET_SUFFIXES.iter().any(|suffix| upper.ends_with(suffix)) {
            command.env_remove(name);
        }
    }
}

/// Kills the program and, on Unix, its whole process group, so no pipe stays open behind it.
pub fn kill_group(child: &mut Child) {
    #[cfg(unix)]
    {
        let group = format!("-{}", child.id());
        let _ = Command::new("kill").args(["-KILL", "--", &group]).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}
