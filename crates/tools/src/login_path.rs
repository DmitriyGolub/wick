//! The login shell's PATH for the commands wick starts, when wick itself was started by a
//! launcher (a desktop app, launchd, cron) that gave it only the system folders: without it
//! the shell finds no `brew`, `node` or `cargo`. Read once from a non-interactive login shell
//! and kept for a day; a PATH set up by a terminal is left alone and costs nothing.

use std::ffi::{OsStr, OsString};
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime};

/// What a PATH holds when nobody added anything to it.
const SYSTEM_FOLDERS: &[&str] = &[
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
    "/usr/local/bin",
    "/usr/local/sbin",
];
const MARKER: &str = "WICK_LOGIN_PATH=";
const SCRIPT: &str = "printf '\\n%s%s\\n' WICK_LOGIN_PATH= \"$PATH\"";
/// A profile that takes longer than this is given up on; the commands keep wick's PATH.
const PROFILE_TIMEOUT: Duration = Duration::from_secs(3);
const CACHE_AGE: Duration = Duration::from_hours(24);

static CACHE_FILE: OnceLock<PathBuf> = OnceLock::new();
static FOUND: OnceLock<Option<OsString>> = OnceLock::new();

/// Where the login PATH is kept between runs; looks for it in the background right away.
pub fn find_login_path(cache_file: PathBuf) {
    let _ = CACHE_FILE.set(cache_file);
    std::thread::spawn(login_path);
}

/// Gives `command` the login shell's PATH when wick's own is only the system folders.
pub fn use_login_path(command: &mut Command) {
    if let Some(path) = login_path() {
        command.env("PATH", path);
    }
}

/// The PATH the commands wick starts search.
pub(crate) fn command_path() -> Option<OsString> {
    login_path().cloned().or_else(|| std::env::var_os("PATH"))
}

fn login_path() -> Option<&'static OsString> {
    FOUND
        .get_or_init(|| {
            let current = std::env::var_os("PATH").unwrap_or_default();
            if !thin(&current) {
                return None;
            }
            let shell = std::env::var_os("SHELL")
                .filter(|shell| !shell.is_empty())
                .unwrap_or_else(|| "/bin/sh".into());
            let cache_file = CACHE_FILE.get();
            let login = cache_file
                .and_then(|file| cached(file, &shell))
                .or_else(|| {
                    let found = capture(&shell, PROFILE_TIMEOUT)?;
                    if let Some(file) = cache_file {
                        remember(file, &shell, &found);
                    }
                    Some(found)
                })?;
            merged(&login, &current)
        })
        .as_ref()
}

/// True when every folder on `path` is a system folder, as a launcher sets it.
fn thin(path: &OsStr) -> bool {
    std::env::split_paths(path)
        .filter(|folder| !folder.as_os_str().is_empty())
        .all(|folder| {
            SYSTEM_FOLDERS
                .iter()
                .any(|system| folder == Path::new(system))
        })
}

/// The login folders first, then those only wick's PATH had.
fn merged(login: &OsStr, current: &OsStr) -> Option<OsString> {
    let mut folders: Vec<PathBuf> = std::env::split_paths(login)
        .filter(|folder| !folder.as_os_str().is_empty())
        .collect();
    for folder in std::env::split_paths(current) {
        if !folder.as_os_str().is_empty() && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    std::env::join_paths(folders).ok()
}

/// The PATH a non-interactive login shell ends up with; `None` when it fails or takes longer
/// than `timeout`.
fn capture(shell: &OsStr, timeout: Duration) -> Option<OsString> {
    let mut command = Command::new(shell);
    let name = Path::new(shell)
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    if matches!(name.as_str(), "csh" | "tcsh") {
        #[cfg(unix)]
        std::os::unix::process::CommandExt::arg0(&mut command, format!("-{name}"));
    } else {
        command.arg("-l");
    }
    command
        .args(["-c", SCRIPT])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(home) = std::env::var_os("HOME") {
        command.current_dir(home);
    }
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().ok()?;
    let stdout = child.stdout.take()?;
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let found = std::io::BufReader::new(stdout)
            .lines()
            .map_while(Result::ok)
            .find_map(|line| line.strip_prefix(MARKER).map(str::to_owned));
        let _ = sender.send(found);
    });
    let found = receiver.recv_timeout(timeout).ok().flatten();
    crate::process::kill_group(&mut child);
    found.filter(|path| !path.is_empty()).map(OsString::from)
}

/// The PATH saved for `shell` less than a day ago.
fn cached(file: &Path, shell: &OsStr) -> Option<OsString> {
    let age = SystemTime::now()
        .duration_since(std::fs::metadata(file).ok()?.modified().ok()?)
        .ok()?;
    if age > CACHE_AGE {
        return None;
    }
    let text = std::fs::read_to_string(file).ok()?;
    let (saved_shell, path) = text.split_once('\n')?;
    (saved_shell == shell.to_string_lossy() && !path.trim().is_empty())
        .then(|| OsString::from(path.trim_end()))
}

fn remember(file: &Path, shell: &OsStr, path: &OsStr) {
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let text = format!("{}\n{}\n", shell.to_string_lossy(), path.to_string_lossy());
    let _ = std::fs::write(file, text);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_a_path_of_system_folders_counts_as_thin() {
        assert!(thin(OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin")));
        assert!(thin(OsStr::new("")));
        assert!(!thin(OsStr::new("/opt/homebrew/bin:/usr/bin:/bin")));
    }

    #[test]
    fn login_folders_come_first_and_wicks_own_are_kept() {
        let path = merged(
            OsStr::new("/opt/homebrew/bin:/usr/bin:/bin"),
            OsStr::new("/usr/bin:/bin:/usr/sbin"),
        );
        assert_eq!(
            path.as_deref(),
            Some(OsStr::new("/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin"))
        );
    }

    #[test]
    fn the_path_comes_from_the_login_shell_despite_its_chatter() {
        let directory = tempfile::tempdir().unwrap();
        let shell = directory.path().join("fake-shell");
        std::fs::write(
            &shell,
            "#!/bin/sh\necho welcome\nPATH=/opt/fake/bin:/usr/bin:/bin\nexport PATH\nshift\nexec /bin/sh \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&shell, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let found = capture(shell.as_os_str(), Duration::from_secs(5));
        assert_eq!(
            found.as_deref(),
            Some(OsStr::new("/opt/fake/bin:/usr/bin:/bin"))
        );
    }

    #[test]
    fn the_saved_path_belongs_to_one_shell() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("state/login-path");
        remember(
            &file,
            OsStr::new("/bin/zsh"),
            OsStr::new("/opt/homebrew/bin:/usr/bin"),
        );
        assert_eq!(
            cached(&file, OsStr::new("/bin/zsh")).as_deref(),
            Some(OsStr::new("/opt/homebrew/bin:/usr/bin"))
        );
        assert_eq!(cached(&file, OsStr::new("/bin/bash")), None);
    }

    #[test]
    fn a_profile_that_hangs_is_given_up_on() {
        let directory = tempfile::tempdir().unwrap();
        let shell = directory.path().join("slow-shell");
        std::fs::write(&shell, "#!/bin/sh\nsleep 30\n").unwrap();
        std::fs::set_permissions(&shell, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let started = std::time::Instant::now();
        assert_eq!(capture(shell.as_os_str(), Duration::from_millis(300)), None);
        assert!(started.elapsed() < Duration::from_secs(3));
    }
}
