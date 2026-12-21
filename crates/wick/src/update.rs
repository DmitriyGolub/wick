//! Tells the user when a newer wick is out: a GitHub check at most once a day, in the background.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use wick_wire::Client;

use crate::paths::Paths;

const RELEASES: &str = "https://api.github.com/repos/DmitriyGolub/wick/releases?per_page=10";
const BREW_FORMULA: &str =
    "https://raw.githubusercontent.com/DmitriyGolub/homebrew-tap/main/Formula/wick.rb";
const BREW_UPGRADE: &str = "brew upgrade wick";
const CHECK_EVERY: Duration = Duration::from_hours(24);
const TIMEOUT: Duration = Duration::from_secs(5);
const INSTALL_SH: &str =
    "curl -fsSL https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.sh | sh";
const INSTALL_PS1: &str =
    "irm https://raw.githubusercontent.com/DmitriyGolub/wick/main/install.ps1 | iex";
const CARGO_INSTALL: &str = "cargo install --git https://github.com/DmitriyGolub/wick wick-cli";

/// The notice from the last check, if it found a newer version.
pub fn cached_notice() -> Option<String> {
    if disabled() {
        return None;
    }
    let cache = read_cache(&cache_file())?;
    notice(cache["latest"].as_str()?)
}

/// Asks GitHub when the last check is a day old; calls `found` with a notice if there is news.
pub fn check_in_background(found: impl FnOnce(String) + Send + 'static) {
    if disabled() {
        return;
    }
    let file = cache_file();
    let checked = read_cache(&file)
        .and_then(|cache| cache["checked"].as_u64())
        .unwrap_or(0);
    if now().saturating_sub(checked) < CHECK_EVERY.as_secs() {
        return;
    }
    std::thread::spawn(move || {
        let Some(latest) = latest_available() else {
            return;
        };
        if let Some(parent) = file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(
            &file,
            json!({"checked": now(), "latest": latest}).to_string(),
        );
        if let Some(text) = notice(&latest) {
            found(text);
        }
    });
}

/// The newest version the last check found, whether or not it is newer.
pub fn last_seen() -> Option<String> {
    Some(read_cache(&cache_file())?["latest"].as_str()?.to_owned())
}

/// What the user can install now: the tap's formula for brew, since it lags behind releases.
fn latest_available() -> Option<String> {
    let client = Client::new();
    if upgrade_command() == BREW_UPGRADE {
        return formula_version(&client.get_text(BREW_FORMULA, None, TIMEOUT)?);
    }
    newest(&client.get_json(RELEASES, None, TIMEOUT)?)
}

fn formula_version(formula: &str) -> Option<String> {
    formula.lines().find_map(|line| {
        let value = line.trim().strip_prefix("version ")?;
        Some(value.trim_matches('"').to_owned())
    })
}

/// The highest published version; GitHub's `latest` endpoint skips pre-releases, so the list is read.
fn newest(releases: &Value) -> Option<String> {
    releases
        .as_array()?
        .iter()
        .filter(|release| release["draft"] != true)
        .filter_map(|release| release["tag_name"].as_str())
        .map(|tag| tag.trim_start_matches('v').to_owned())
        .max_by_key(|version| version_key(version))
}

fn notice(latest: &str) -> Option<String> {
    is_newer(latest, env!("CARGO_PKG_VERSION"))
        .then(|| format!("wick {latest} is out · wick update"))
}

/// `wick update`: the same way wick was installed, brew or the install script.
pub fn install_latest() -> ExitCode {
    let command = upgrade_command();
    println!("running: {command}");
    let status = if cfg!(windows) {
        std::process::Command::new("powershell")
            .args(["-ExecutionPolicy", "ByPass", "-c", command])
            .status()
    } else {
        std::process::Command::new("sh")
            .args(["-c", command])
            .status()
    };
    match status {
        Ok(status) if status.success() => {
            let _ = std::fs::remove_file(cache_file());
            ExitCode::SUCCESS
        }
        Ok(_) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("wick: cannot run the update: {error}");
            ExitCode::FAILURE
        }
    }
}

fn disabled() -> bool {
    ["WICK_NO_UPDATE_CHECK", "CI"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// The command that installs the newest wick the way this one was installed.
pub fn upgrade_command() -> &'static str {
    let binary = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .unwrap_or_default();
    let binary = binary.to_string_lossy();
    if binary.contains("/Cellar/") || binary.contains("/homebrew/") {
        BREW_UPGRADE
    } else if binary.contains("/.cargo/bin/") {
        CARGO_INSTALL
    } else if cfg!(windows) {
        INSTALL_PS1
    } else {
        INSTALL_SH
    }
}

fn cache_file() -> PathBuf {
    Paths::detect().state.join("update.json")
}

fn read_cache(file: &Path) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Compares `1.2.3` numbers first; a version without a suffix is newer than one with it.
fn is_newer(candidate: &str, current: &str) -> bool {
    version_key(candidate) > version_key(current)
}

fn version_key(version: &str) -> (Vec<u64>, bool, String) {
    let (numbers, suffix) = version.split_once('-').unwrap_or((version, ""));
    let numbers = numbers
        .split('.')
        .map(|part| part.parse().unwrap_or(0))
        .collect();
    (numbers, suffix.is_empty(), suffix.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_versions_with_and_without_suffixes() {
        assert!(is_newer("0.0.2", "0.0.1-a"));
        assert!(is_newer("0.0.1", "0.0.1-a"));
        assert!(is_newer("0.0.1-b", "0.0.1-a"));
        assert!(is_newer("0.1.0", "0.0.9"));
        assert!(!is_newer("0.0.1-a", "0.0.1-a"));
        assert!(!is_newer("0.0.1-a", "0.0.1"));
    }

    #[test]
    fn reads_the_version_from_the_formula() {
        let formula = "class Wick < Formula\n  desc \"x\"\n  version \"0.0.2\"\n";
        assert_eq!(formula_version(formula).as_deref(), Some("0.0.2"));
    }

    #[test]
    fn picks_the_highest_tag_and_skips_drafts() {
        let releases = json!([
            {"tag_name": "v0.0.2-a", "draft": false},
            {"tag_name": "v0.1.0", "draft": true},
            {"tag_name": "v0.0.10", "draft": false}
        ]);
        assert_eq!(newest(&releases).as_deref(), Some("0.0.10"));
    }
}
