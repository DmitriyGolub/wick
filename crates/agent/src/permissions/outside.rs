//! Commands that must run outside the sandbox: those on the `outside_sandbox` list, and programs
//! that crashed inside it earlier in the session.

use super::Permissions;
use super::command::{is_read_only, split_command};
use super::lists::lists;
use super::rule::is_subcommand;

/// The words `bash` puts in its advice after a sandboxed program died by a crash signal; the
/// same text as `wick_tools::CRASHED_IN_SANDBOX`.
pub const CRASHED_IN_SANDBOX: &str = "crashed inside the sandbox";

impl Permissions {
    /// True when `command` should leave the sandbox from the start: it names an entry of the
    /// `outside_sandbox` list, or a program that crashed inside the sandbox in this session.
    pub fn runs_outside_sandbox(&self, command: &str) -> bool {
        let lowered = command.to_lowercase();
        let listed = lists()
            .outside_sandbox
            .iter()
            .any(|entry| lowered.contains(&entry.text.to_lowercase()));
        listed
            || programs(command)
                .iter()
                .any(|program| self.crashed_in_sandbox.contains(program))
    }

    /// Notes the programs of a sandboxed `command` whose reply says it crashed there, so their
    /// next calls ask to run outside up front.
    pub fn note_sandbox_crash(&mut self, command: &str, reply: &str) {
        if reply.contains(CRASHED_IN_SANDBOX) {
            self.crashed_in_sandbox.extend(programs(command));
        }
    }

    /// Programs noted with `note_sandbox_crash`, for `/permissions`.
    pub fn crashed_programs(&self) -> impl Iterator<Item = &String> {
        self.crashed_in_sandbox.iter()
    }
}

/// The programs a command runs, by name and subcommand (`npx playwright`), leaving out `cd` and
/// read-only parts, which do not crash a sandbox.
fn programs(command: &str) -> Vec<String> {
    let parts = split_command(command).unwrap_or_else(|| vec![command.to_owned()]);
    parts
        .iter()
        .filter(|part| !is_read_only(part))
        .filter_map(|part| program(part))
        .collect()
}

/// The first shell word of `part` after `NAME=value` settings, quotes respected, and the
/// second word when it is a subcommand.
fn program(part: &str) -> Option<String> {
    let words = shell_words(part);
    let mut words = words
        .iter()
        .skip_while(|word| word.split_once('=').is_some_and(|(name, _)| is_name(name)));
    let first = words.next()?;
    Some(match words.next() {
        Some(second) if is_subcommand(second) => format!("{first} {second}"),
        _ => first.clone(),
    })
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// Words split at spaces outside quotes, with the quotes taken off.
fn shell_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for character in text.chars() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (None, '\'' | '"') => quote = Some(character),
            (None, _) if character.is_whitespace() => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(character),
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::permissions::Mode;

    #[test]
    fn names_the_program_with_its_subcommand() {
        assert_eq!(
            program("npx playwright test"),
            Some("npx playwright".into())
        );
        assert_eq!(
            program("\"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome\" --headless"),
            Some("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome".into())
        );
        assert_eq!(program("DEBUG=1 ./render --fast"), Some("./render".into()));
        assert_eq!(program("  "), None);
    }

    #[test]
    fn a_program_that_crashed_in_the_sandbox_leaves_it_next_time() {
        let mut permissions = Permissions::new(Mode::Ask, &[], &[], &[]);
        assert!(!permissions.runs_outside_sandbox("./render a.html"));
        permissions.note_sandbox_crash("cd out && ./render a.html", "exit 1");
        assert!(!permissions.runs_outside_sandbox("./render a.html"));
        let reply = format!("exit 134\nsandbox: this may have been blocked … {CRASHED_IN_SANDBOX}");
        permissions.note_sandbox_crash("cd out && ./render a.html", &reply);
        assert!(permissions.runs_outside_sandbox("ls && ./render b.html"));
        assert!(!permissions.runs_outside_sandbox("cd out"));
        assert!(!permissions.runs_outside_sandbox("cargo test"));
        assert_eq!(
            permissions.crashed_programs().collect::<Vec<_>>(),
            ["./render"]
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn browsers_and_app_bundles_leave_the_sandbox_on_macos() {
        let permissions = Permissions::new(Mode::Ask, &[], &[], &[]);
        assert!(permissions.runs_outside_sandbox(
            "\"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome\" --headless --print-to-pdf=a.pdf a.html"
        ));
        assert!(permissions.runs_outside_sandbox("npx playwright test"));
        assert!(!permissions.runs_outside_sandbox("cargo test"));
        assert!(!permissions.runs_outside_sandbox("pandoc a.html -o a.pdf"));
    }
}
