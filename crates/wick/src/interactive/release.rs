//! `/release-notes`, `/upgrade` and `/feedback`: this version, the next one, and a bug report.

use std::fmt::Write;
use std::time::Duration;

use serde_json::Value;

use super::Interface;
use super::host::in_background;

const REPOSITORY: &str = "https://github.com/DmitriyGolub/wick";
const RELEASE_API: &str = "https://api.github.com/repos/DmitriyGolub/wick/releases/tags/v";
const TIMEOUT: Duration = Duration::from_secs(10);
/// Lines of release notes shown; the rest is on the release page.
const NOTES_SHOWN: usize = 40;
/// Lines of the update's output shown when it ends.
const OUTPUT_SHOWN: usize = 8;
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `/release-notes`: the GitHub release of the running version, fetched in the background.
pub fn notes(interface: &mut Interface) {
    interface.say(&format!("fetching the notes of wick {VERSION}…"));
    in_background(
        &interface.sender,
        || wick_wire::Client::new().get_json(&format!("{RELEASE_API}{VERSION}"), None, TIMEOUT),
        |interface, release| {
            for line in notes_lines(release.as_ref()) {
                interface.say(&line);
            }
            interface.finished.push(String::new());
        },
    );
}

fn notes_lines(release: Option<&Value>) -> Vec<String> {
    let page = format!("{REPOSITORY}/releases");
    let Some(body) = release.and_then(|release| release["body"].as_str()) else {
        return vec![format!(
            "no published notes for {VERSION} (offline, or a build from source); see {page}"
        )];
    };
    let mut lines: Vec<String> = body
        .lines()
        .map(|line| line.trim_end().to_owned())
        .collect();
    if lines.len() > NOTES_SHOWN {
        lines.truncate(NOTES_SHOWN);
        lines.push(format!("… the rest at {page}/tag/v{VERSION}"));
    }
    lines
}

/// `/upgrade`: how to update; `/upgrade run` runs it and shows how it went.
pub fn upgrade(interface: &mut Interface, argument: Option<&str>) {
    let command = crate::update::upgrade_command();
    if argument != Some("run") {
        let latest = crate::update::last_seen()
            .map_or_else(|| "not checked yet".to_owned(), |latest| latest.clone());
        interface.say(&format!("wick {VERSION} · newest seen {latest}"));
        interface.say(&format!("update: {command}"));
        interface.say("/upgrade run runs it now; the new version starts with the next wick");
        interface.finished.push(String::new());
        return;
    }
    interface.say(&format!("running: {command}"));
    in_background(
        &interface.sender,
        move || run_update(command),
        |interface, (succeeded, output)| {
            for line in last_lines(&output, OUTPUT_SHOWN) {
                interface.say(&format!("  {line}"));
            }
            interface.say(if succeeded {
                "updated; restart wick to use the new version"
            } else {
                "the update failed; run the command in a shell to see why"
            });
            interface.finished.push(String::new());
        },
    );
}

fn run_update(command: &str) -> (bool, String) {
    let mut process = if cfg!(windows) {
        let mut process = std::process::Command::new("powershell");
        process.args(["-ExecutionPolicy", "ByPass", "-c", command]);
        process
    } else {
        let mut process = std::process::Command::new("sh");
        process.args(["-c", command]);
        process
    };
    match process.stdin(std::process::Stdio::null()).output() {
        Ok(output) => {
            let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
            text.push_str(&String::from_utf8_lossy(&output.stderr));
            (output.status.success(), text)
        }
        Err(error) => (false, format!("cannot run it: {error}")),
    }
}

fn last_lines(text: &str, count: usize) -> Vec<&str> {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(count)..].to_vec()
}

/// `/feedback [TEXT]` or `/bug`: opens a new GitHub issue with the version and the system filled
/// in; the conversation is never sent.
pub fn feedback(interface: &mut Interface, text: Option<&str>) {
    let url = issue_url(text.unwrap_or_default());
    if open_in_browser(&url) {
        interface.say("opened a new issue in the browser; only the version and system are in it");
    } else {
        interface.say("open this to report it; only the version and system are in it:");
    }
    interface.say(&url);
    interface.finished.push(String::new());
}

fn issue_url(text: &str) -> String {
    let title = text.lines().next().unwrap_or_default();
    let body = format!(
        "{text}\n\n**What happened**\n\n**What you expected**\n\n**Steps**\n\n---\nwick {VERSION} \
         · {} {} · TERM_PROGRAM={}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        std::env::var("TERM_PROGRAM").unwrap_or_default()
    );
    format!(
        "{REPOSITORY}/issues/new?title={}&body={}",
        encoded(title),
        encoded(body.trim_start())
    )
}

/// Percent-encodes everything but letters, digits and `-._~`, as a URL query value needs.
fn encoded(text: &str) -> String {
    let mut output = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            output.push(char::from(byte));
        } else {
            let _ = write!(output, "%{byte:02X}");
        }
    }
    output
}

/// Opens `url` with the system's opener; false when there is none or it failed.
pub fn open_in_browser(url: &str) -> bool {
    let (program, arguments): (&str, Vec<&str>) = if cfg!(target_os = "macos") {
        ("open", vec![url])
    } else if cfg!(windows) {
        ("cmd", vec!["/C", "start", "", url])
    } else {
        ("xdg-open", vec![url])
    };
    if std::env::var_os("SSH_CONNECTION").is_some() {
        return false;
    }
    std::process::Command::new(program)
        .args(arguments)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_issue_holds_the_version_and_system_but_nothing_else() {
        let url = issue_url("crash on /diff");
        assert!(url.starts_with(
            "https://github.com/DmitriyGolub/wick/issues/new?title=crash%20on%20%2Fdiff&body="
        ));
        assert!(url.contains(&encoded(VERSION)));
        assert!(url.contains(std::env::consts::OS));
        assert_eq!(encoded("a b&c=d/é"), "a%20b%26c%3Dd%2F%C3%A9");
    }

    #[test]
    fn notes_are_cut_and_missing_ones_point_to_the_page() {
        let long = (0..50)
            .map(|line| format!("- change {line}"))
            .collect::<Vec<_>>();
        let release = json!({"body": long.join("\n")});
        let lines = notes_lines(Some(&release));
        assert_eq!(lines.len(), NOTES_SHOWN + 1);
        assert!(lines[NOTES_SHOWN].contains("/releases/tag/v"));
        assert!(notes_lines(None)[0].contains("no published notes"));
        assert_eq!(last_lines("a\n\nb\nc\n", 2), ["b", "c"]);
    }
}
