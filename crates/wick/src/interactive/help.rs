//! `/help`, and what to say when someone types a command another agent has and wick has not.

use super::Interface;

/// The keys, `·` between them; `/help` prints the lines and `?` lays the keys out in columns.
pub const KEYS: [&str; 8] = [
    "Enter sends · Shift+Enter, Ctrl+J or \\ Enter new line · ↑ ↓ history · Ctrl+R search",
    "Esc stops the turn · Ctrl+C clears the input, twice quits · Shift+Tab switches the mode",
    "Esc Esc clears the input, ↑ brings it back · ↑ edits a queued message · Ctrl+_ undoes",
    "Ctrl+G or Ctrl+X Ctrl+E opens $EDITOR · Ctrl+K Ctrl+Y cut and paste · Ctrl+Z suspends",
    "/ commands · @ files · !command shell · Ctrl+V or a pasted picture path adds an image",
    "Ctrl+O the whole transcript in $PAGER · Alt+T thoughts whole or one line · Esc Esc on an empty input rewinds",
    "Ctrl+T shows or hides the todo list · # text on its own line adds it to AGENTS.md",
    "↓ on an empty input selects an agent · Ctrl+X Ctrl+K stops all agents · Ctrl+B backgrounds a command",
];

const USAGE_WIDTH: usize = 21;

/// Commands people bring from other agents that wick has no name for, with what does it here.
const HABITS: &[(&str, &str)] = &[
    (
        "/cd",
        "wick stays in the folder it started in; /add-dir lets the model reach another",
    ),
    (
        "/todos",
        "Ctrl+T shows or hides the todo list; the row above the input follows it",
    ),
    (
        "/thinking",
        "Alt+T shows thoughts whole or as one line; /effort sets how hard the model thinks",
    ),
    ("/transcript", "Ctrl+O opens the whole transcript in $PAGER"),
    (
        "/keybindings",
        "the keys are fixed for now; ? on an empty input lists them",
    ),
    (
        "/stop",
        "Esc stops the turn; /jobs stop ID stops a command left running",
    ),
    (
        "/ide",
        "wick has no IDE link; paths in answers are links your terminal opens",
    ),
];

/// The hint for a command another agent has, when wick does it another way.
pub fn habit(name: &str) -> Option<&'static str> {
    HABITS
        .iter()
        .find(|(habit, _)| *habit == name)
        .map(|(_, hint)| *hint)
}

pub fn help(interface: &mut Interface) {
    for line in KEYS {
        interface.say(line);
    }
    for command in super::commands::COMMANDS {
        let usage = format!("{} {}", command.name, command.arguments);
        for line in row(usage.trim_end(), command.help) {
            interface.say(&line);
        }
    }
    for line in row(
        "/NAME [TEXT]",
        "start the skill NAME, with TEXT as its arguments",
    ) {
        interface.say(&line);
    }
    interface.say("");
    interface.say("type / for a list that narrows as you type · Tab completes, Enter runs");
    interface.say("wick -c continues the last conversation, wick -r ID a chosen one");
    interface.finished.push(String::new());
}

/// A command and what it does, in two columns; a usage too long for the first column gets a
/// line of its own and the text goes under it.
fn row(usage: &str, help: &str) -> Vec<String> {
    if usage.chars().count() + 2 <= USAGE_WIDTH {
        return vec![format!("{usage:<USAGE_WIDTH$}{help}")];
    }
    vec![usage.to_owned(), format!("{:USAGE_WIDTH$}{help}", "")]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_usages_keep_their_text_apart() {
        assert_eq!(
            row("/mode [MODE]", "switch"),
            [format!("{:<21}switch", "/mode [MODE]")]
        );
        let long = row("/mcp [NAME|restart NAME]", "MCP servers");
        assert_eq!(long[0], "/mcp [NAME|restart NAME]");
        assert_eq!(long[1], format!("{}MCP servers", " ".repeat(USAGE_WIDTH)));
    }

    #[test]
    fn habits_are_not_commands_and_point_to_ones_that_are() {
        for (name, _) in HABITS {
            assert!(super::super::commands::find(name).is_none(), "{name}");
        }
        assert!(habit("/cd").is_some_and(|hint| hint.contains("/add-dir")));
        assert!(habit("/status").is_none());
    }
}
