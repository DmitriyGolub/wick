//! A Seatbelt profile for `sandbox-exec`: everything is allowed except writes outside the
//! granted folders, the terminal, launching apps, signals to programs the command did not
//! start and, unless allowed, the network beyond loopback.

use std::fmt::Write;
use std::path::PathBuf;

use super::Grants;

#[cfg(target_os = "macos")]
pub const PROGRAM: &str = "/usr/bin/sandbox-exec";

const BASE: &str = "(version 1)\n(allow default)\n(deny file-write*)\n";

const DEVICES: &str = "(allow file-write* (literal \"/dev/null\") (literal \"/dev/zero\") \
(literal \"/dev/dtracehelper\") (regex #\"^/dev/fd/\"))\n";

/// Reading or typing into the user's terminal would reach wick's own prompt.
const TERMINAL: &str = "(deny file-read* file-write* file-ioctl (literal \"/dev/tty\") (regex #\"^/dev/ttys[0-9]+$\"))\n";

/// `open` and `osascript` ask Launch Services to start an app, which runs outside the sandbox.
const LAUNCHING: &str = "(deny mach-lookup (global-name-prefix \"com.apple.coreservices.\") \
(global-name-prefix \"com.apple.lsd\"))\n";

/// `pkill node` or `killall node` would stop every such program of the user, other projects'
/// servers included; a command may signal only what it started itself.
const SIGNALS: &str = "(deny signal)\n(allow signal (target same-sandbox))\n";

/// With the network off, loopback stays open, as in Codex: a dev server can listen and tests
/// can reach it. Binding any address is allowed, but only connections from and to this
/// machine get through.
const NO_NETWORK: &str = "(deny network*)\n\
(allow network-bind (local ip \"*:*\"))\n\
(allow network-inbound (local ip \"localhost:*\"))\n\
(allow network-outbound (remote ip \"localhost:*\"))\n";

/// The profile text and the `-D` parameters its paths are passed in, so no path is ever
/// quoted into the profile.
pub fn profile(grants: &Grants, network: bool) -> (String, Vec<(String, PathBuf)>) {
    let mut profile = String::from(BASE);
    let mut parameters = Vec::new();
    rule(
        &mut profile,
        &mut parameters,
        "allow",
        "WRITABLE",
        &grants.writable,
    );
    profile.push_str(DEVICES);
    rule(
        &mut profile,
        &mut parameters,
        "deny",
        "PROTECTED",
        &grants.protected,
    );
    profile.push_str(TERMINAL);
    profile.push_str(LAUNCHING);
    profile.push_str(SIGNALS);
    if !network {
        profile.push_str(NO_NETWORK);
    }
    (profile, parameters)
}

#[cfg(target_os = "macos")]
pub fn command(script: &str, grants: &Grants, network: bool) -> std::process::Command {
    let (profile, parameters) = profile(grants, network);
    let mut command = std::process::Command::new(PROGRAM);
    command.arg("-p").arg(profile);
    for (name, path) in parameters {
        let mut definition = std::ffi::OsString::from(format!("{name}="));
        definition.push(path);
        command.arg("-D").arg(definition);
    }
    command.args(["/bin/sh", "-c", script]);
    command
}

fn rule(
    profile: &mut String,
    parameters: &mut Vec<(String, PathBuf)>,
    action: &str,
    prefix: &str,
    paths: &[PathBuf],
) {
    if paths.is_empty() {
        return;
    }
    let mut filters = String::new();
    for (index, path) in paths.iter().enumerate() {
        let name = format!("{prefix}_{index}");
        let _ = write!(filters, " (subpath (param \"{name}\"))");
        parameters.push((name, path.clone()));
    }
    let _ = writeln!(profile, "({action} file-write*{filters})");
}
