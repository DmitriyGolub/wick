//! Finding a Chromium browser on this machine and starting it with its own profile and the
//! `DevTools` port open; or reaching the one an earlier wick started with that profile.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use super::cdp::Connection;

/// How long a starting browser may take to open its `DevTools` port.
const START_TIMEOUT: Duration = Duration::from_secs(20);
const PORT_FILE: &str = "DevToolsActivePort";

/// The browsers tried in order, by the name of their program on each system.
#[cfg(target_os = "macos")]
const MAC_APPS: [&str; 6] = [
    "Google Chrome",
    "Chromium",
    "Microsoft Edge",
    "Brave Browser",
    "Google Chrome Canary",
    "Vivaldi",
];
#[cfg(all(unix, not(target_os = "macos")))]
const LINUX_PROGRAMS: [&str; 8] = [
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "microsoft-edge",
    "microsoft-edge-stable",
    "brave-browser",
    "brave",
];

/// The browser `configured` names, else the first one installed.
pub fn find(configured: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = configured {
        return path.is_file().then(|| path.to_path_buf());
    }
    candidates().into_iter().find(|path| path.is_file())
}

#[cfg(target_os = "macos")]
fn candidates() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut folders = vec![PathBuf::from("/Applications")];
    folders.extend(home.map(|home| home.join("Applications")));
    folders
        .iter()
        .flat_map(|folder| {
            MAC_APPS.iter().map(move |app| {
                folder
                    .join(format!("{app}.app"))
                    .join("Contents/MacOS")
                    .join(app)
            })
        })
        .collect()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn candidates() -> Vec<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    LINUX_PROGRAMS
        .iter()
        .flat_map(|program| folders.iter().map(move |folder| folder.join(program)))
        .collect()
}

#[cfg(windows)]
fn candidates() -> Vec<PathBuf> {
    let programs = [
        "Google/Chrome/Application/chrome.exe",
        "Microsoft/Edge/Application/msedge.exe",
        "BraveSoftware/Brave-Browser/Application/brave.exe",
        "Chromium/Application/chrome.exe",
    ];
    ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .flat_map(|root| {
            programs
                .iter()
                .map(move |program| PathBuf::from(&root).join(program))
        })
        .collect()
}

/// A running browser: the connection to it, and the process when this wick started it.
pub struct Started {
    pub connection: Connection,
    pub child: Option<Child>,
}

/// Reaches the browser already running with `profile`, or starts `program` with it.
pub fn connect_or_start(program: &Path, profile: &Path, headless: bool) -> Result<Started, String> {
    if let Some(connection) = reach(profile) {
        return Ok(Started {
            connection,
            child: None,
        });
    }
    std::fs::create_dir_all(profile).map_err(|error| {
        format!(
            "cannot make the browser profile {}: {error}",
            profile.display()
        )
    })?;
    let _ = std::fs::remove_file(profile.join(PORT_FILE));
    let mut child = command(program, profile, headless)
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", program.display()))?;
    let started = Instant::now();
    while started.elapsed() < START_TIMEOUT {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "{} exited at once ({status}); is another copy using {}?",
                program.display(),
                profile.display()
            ));
        }
        if let Some(connection) = reach(profile) {
            return Ok(Started {
                connection,
                child: Some(child),
            });
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = child.kill();
    Err(format!(
        "{} did not open its `DevTools` port in {} seconds",
        program.display(),
        START_TIMEOUT.as_secs()
    ))
}

/// The browser behind `DevToolsActivePort`, when it still answers.
fn reach(profile: &Path) -> Option<Connection> {
    let text = std::fs::read_to_string(profile.join(PORT_FILE)).ok()?;
    let mut lines = text.lines();
    let port: u16 = lines.next()?.trim().parse().ok()?;
    let path = lines.next()?.trim();
    Connection::open(port, path).ok()
}

fn command(program: &Path, profile: &Path, headless: bool) -> Command {
    let mut command = Command::new(program);
    command
        .arg("--remote-debugging-port=0")
        .arg(format!("--user-data-dir={}", profile.display()))
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-features=Translate,MediaRouter,OptimizationHints",
            "--window-size=1280,900",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if headless {
        command.arg("--headless=new");
    }
    command.arg("about:blank");
    own_group(&mut command);
    command
}

/// The browser gets its own process group, so a Ctrl+C meant for wick does not close it.
#[cfg(unix)]
fn own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt as _;
    command.process_group(0);
}

#[cfg(not(unix))]
fn own_group(_command: &mut Command) {}

/// How to get a browser, for `/doctor` and the note when none is found.
pub fn install_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        "install Google Chrome, Chromium, Edge or Brave, or set [browser] path"
    } else if cfg!(windows) {
        "install Google Chrome or Edge, or set [browser] path"
    } else {
        "install chromium or google-chrome (apt, dnf or snap), or set [browser] path"
    }
}
