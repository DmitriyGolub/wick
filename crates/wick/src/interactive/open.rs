//! `/open`: the files and addresses the last answer names, in a list; Enter opens one with
//! the system's opener.

use super::Interface;
use super::completion::Choice;
use super::share::last_answer;

pub const COMMAND: &str = "/open";

/// What the last answer names, nearest the end first.
fn found(interface: &Interface) -> Vec<String> {
    let answer = interface
        .session
        .as_ref()
        .and_then(|session| last_answer(&session.agent.history))
        .unwrap_or_default();
    let base = std::env::current_dir().unwrap_or_default();
    let mut targets = crate::markdown::targets(&answer, &base);
    targets.reverse();
    targets
}

pub(super) fn open_list(interface: &mut Interface) {
    let home = std::env::var("HOME").unwrap_or_default();
    let choices = found(interface)
        .into_iter()
        .map(|target| {
            let hint = if target.starts_with("http") {
                "browser"
            } else {
                "file"
            };
            let shown = match target.strip_prefix(&home) {
                Some(rest) if !home.is_empty() => format!("~{rest}"),
                _ => target,
            };
            Choice {
                name: shown,
                hint: hint.to_owned(),
            }
        })
        .collect();
    interface.open_choices(COMMAND, choices);
}

/// `/open` alone opens the newest one; `/open TARGET` that one.
pub(super) fn command(interface: &mut Interface, argument: &str) {
    let wanted = argument.trim();
    let target = if wanted.is_empty() {
        found(interface).into_iter().next()
    } else {
        Some(expand(wanted))
    };
    let Some(target) = target else {
        interface.say("the last answer names no file or address");
        return;
    };
    if super::release::open_in_browser(&target) {
        interface.say(&format!("opened {target}"));
    } else {
        interface.say(&format!("could not open {target}"));
    }
}

fn expand(target: &str) -> String {
    match (target.strip_prefix("~/"), std::env::var("HOME")) {
        (Some(rest), Ok(home)) => format!("{home}/{rest}"),
        _ => target.to_owned(),
    }
}
