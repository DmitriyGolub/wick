//! A bubblewrap launch: the whole system mounted read-only, the granted folders writable, a
//! fresh `/dev` without the user's terminal, and no network unless allowed.

use std::ffi::OsString;
use std::path::Path;

use super::Grants;

pub fn arguments(grants: &Grants, network: bool, cwd: &Path, script: &str) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = [
        "--new-session",
        "--die-with-parent",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--unshare-pid",
        "--proc",
        "/proc",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if !network {
        arguments.push("--unshare-net".into());
    }
    for (flag, paths) in [
        ("--bind", &grants.writable),
        ("--ro-bind", &grants.protected),
    ] {
        for path in paths {
            arguments.extend([flag.into(), path.into(), path.into()]);
        }
    }
    arguments.extend([
        "--chdir".into(),
        cwd.into(),
        "--".into(),
        "/bin/sh".into(),
        "-c".into(),
        script.into(),
    ]);
    arguments
}

/// The `bwrap` program once it has started a sandbox here; the reason when it cannot, for
/// example when it is missing or the kernel forbids user namespaces.
#[cfg(target_os = "linux")]
pub fn available() -> Result<&'static Path, String> {
    static PROBE: std::sync::OnceLock<Result<&'static Path, String>> = std::sync::OnceLock::new();
    PROBE.get_or_init(probe).clone()
}

#[cfg(target_os = "linux")]
fn probe() -> Result<&'static Path, String> {
    let installed = Path::new("/usr/bin/bwrap");
    let program = if installed.exists() {
        installed
    } else {
        Path::new("bwrap")
    };
    let grants = Grants::default();
    let output = std::process::Command::new(program)
        .args(arguments(&grants, false, Path::new("/"), "true"))
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| format!("bwrap was not found ({error})"))?;
    if output.status.success() {
        return Ok(program);
    }
    let reason = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "bwrap cannot start a sandbox here: {}",
        reason.lines().next().unwrap_or("no reason given")
    ))
}
