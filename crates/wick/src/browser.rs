//! The browser tool as the rest of wick sees it: its settings from `[browser]`, its place in
//! the tool list, the facts a call's question needs, and how its calls look in the transcript.

use serde::Deserialize;
use serde_json::Value;
use wick_agent::Agent;
use wick_tools::ToolContext;
use wick_tools::browser::{self, Browser, BrowserSettings};

use crate::paths::Paths;
use crate::style::{Color, Painter};

/// `[browser]`: the tool is on when a Chromium browser is found, unless `enabled = false`.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct BrowserConfig {
    pub enabled: bool,
    /// The browser program, when the one found is not the one wanted.
    pub path: Option<String>,
    /// Start without a window; `/browser show` opens one.
    pub headless: bool,
    /// About how many tokens one page may take in a reply.
    pub snapshot_tokens: usize,
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            path: None,
            headless: false,
            snapshot_tokens: 1500,
        }
    }
}

/// The browser with wick's own profile under the state folder, never the user's; off when
/// `allowed` is false, as with a small tool set.
pub fn browser(config: &BrowserConfig, paths: &Paths, allowed: bool) -> Browser {
    Browser::new(BrowserSettings {
        enabled: config.enabled && allowed,
        program: config.path.as_deref().map(crate::trust::home_expanded),
        profile: paths.state.join("browser"),
        headless: config.headless,
        budget_tokens: config.snapshot_tokens,
    })
}

/// Puts the browser tool in the list, or takes `screenshot` out of it when the model turns out
/// not to see images. The list changes only then, so the prompt's start stays cached.
pub fn offer_tool(agent: &mut Agent, tools: &ToolContext) {
    let Some(offered) = tools.browser.spec(agent.sees_images) else {
        return;
    };
    match agent
        .tools
        .iter_mut()
        .find(|tool| tool.name == browser::NAME)
    {
        Some(current) if *current == offered => {}
        Some(current) => *current = offered,
        None => agent.tools.push(offered),
    }
}

/// The call with the site, the element and what would ask, for hosts to pass on.
pub fn describe(name: &str, arguments: &Value, tools: &ToolContext) -> Option<Value> {
    (name == browser::NAME).then(|| browser::describe(arguments, tools))
}

/// The question's body: what the call would do, on which site, with which fields.
pub fn approval_note(arguments: &Value) -> Option<String> {
    arguments["_note"].as_str().map(str::to_owned)
}

/// A browser call in the transcript: its line, then in dim the page it ended on when it went
/// somewhere new, and any note the page raised, such as a new tab, a dialog or a CAPTCHA.
pub fn result_lines(painter: Painter, call: String, output: &str, is_error: bool) -> Vec<String> {
    let started =
        output.starts_with("started the browser") || output.starts_with("the browser was");
    let mut lines = output.lines().skip(usize::from(started));
    let first = lines.next().unwrap_or_default();
    let page = first.strip_prefix("page: ");
    if is_error {
        let reason = output
            .lines()
            .find_map(|line| line.strip_prefix("browser: "))
            .unwrap_or(first);
        let reason: String = reason.chars().take(90).collect();
        return vec![format!(
            "{call} {}",
            painter.paint(Color::Rose, &format!("· {reason}"))
        )];
    }
    let rest: Vec<&str> = lines.collect();
    let diff = rest.iter().any(|line| {
        line.starts_with("~ ")
            || line.starts_with("+ ")
            || line.starts_with("- ")
            || *line == "no visible change"
    });
    let mut shown = vec![call];
    if started {
        let note = output.lines().next().unwrap_or_default();
        shown.push(format!(
            "  {}",
            painter.paint(Color::Dim, &format!("⎿ {note}"))
        ));
    }
    if let (Some(page), false) = (page, diff) {
        shown.push(format!(
            "  {}",
            painter.paint(Color::Dim, &format!("⎿ {page}"))
        ));
    }
    for note in rest.iter().filter(|line| is_note(line)) {
        shown.push(format!(
            "  {}",
            painter.paint(Color::Amber, &format!("⎿ {note}"))
        ));
    }
    shown
}

fn is_note(line: &str) -> bool {
    line.starts_with("a new tab")
        || line.starts_with("CAPTCHA")
        || line.contains(" dialog ")
        || line.starts_with("download")
        || line.starts_with("the download")
        || line.starts_with("a file picker")
}

/// A browser call that only looks, as the explored block shows it: `Snapshot example.com`;
/// `None` for calls that act on the page.
pub fn looking_step(summary: &str) -> Option<(&'static str, String)> {
    let (action, rest) = summary.split_once(' ').unwrap_or((summary, ""));
    let verb = match action {
        "snapshot" => "Snapshot",
        "read" => "Read page",
        "scroll" => "Scroll",
        "tabs" | "tab" => "Tabs",
        "wait" => "Wait",
        _ => return None,
    };
    let site = rest.rsplit_once("· ").map_or(rest, |(_, site)| site).trim();
    let target = match action {
        "scroll" | "wait" => rest.trim().to_owned(),
        _ => site.to_owned(),
    };
    Some((verb, target))
}

/// `/doctor`'s finding about the browser: the one the tool starts, or how to get one.
pub fn doctor_finding(browser: &Browser) -> Result<String, String> {
    match browser.program() {
        Some(path) => Ok(format!(
            "{} (the browser tool's own profile)",
            path.display()
        )),
        None => Err(format!(
            "none found, no browser tool; {}",
            browser::install_hint()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_shows_the_page_and_a_diff_does_not() {
        let painter = Painter::plain();
        let page = "page: Docs — https://example.com/\n# Docs\n[e1] link \"Home\"";
        let lines = result_lines(painter, "browser open".into(), page, false);
        assert_eq!(lines.len(), 2);
        assert!(lines[1].contains("Docs — https://example.com/"));
        let started = format!("started the browser headless\n{page}");
        let lines = result_lines(painter, "browser open".into(), &started, false);
        assert_eq!(lines.len(), 3, "{lines:?}");
        let diff = "page: Docs — https://example.com/\n~ [e1] textbox \"Name\" value=\"a\"";
        assert_eq!(
            result_lines(painter, "browser type".into(), diff, false).len(),
            1
        );
    }

    #[test]
    fn looking_calls_group_and_acting_ones_do_not() {
        assert_eq!(
            looking_step("snapshot · example.com"),
            Some(("Snapshot", "example.com".to_owned()))
        );
        assert_eq!(
            looking_step("scroll down · example.com"),
            Some(("Scroll", "down · example.com".to_owned()))
        );
        assert_eq!(looking_step("click \"Sign in\" · example.com"), None);
    }

    #[test]
    fn notes_and_errors_stand_out() {
        let painter = Painter::plain();
        let tab = "page: A — https://a.test/\na new tab opened and is now active (tab 2)\n+ x";
        let lines = result_lines(painter, "browser click".into(), tab, false);
        assert!(lines.iter().any(|line| line.contains("a new tab opened")));
        let error = "page: A — https://a.test/\nbrowser: no element e9 on the page now";
        let lines = result_lines(painter, "browser click".into(), error, true);
        assert!(lines[0].ends_with("· no element e9 on the page now"));
    }
}
