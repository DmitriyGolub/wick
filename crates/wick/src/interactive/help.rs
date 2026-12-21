//! `/help`, and what to say when someone types a command another agent has and wick has not.

use super::Interface;

const USAGE_WIDTH: usize = 19;

/// Commands people bring from other agents that wick has no name for, with what does it here.
const HABITS: &[(&str, &str)] = &[
    (
        "/redo",
        "wick has no /redo: /rewind goes back to any earlier prompt, files and all",
    ),
    (
        "/cd",
        "wick stays in the folder it started in; /add-dir lets the model reach another",
    ),
    (
        "/todos",
        "Ctrl+T shows the model's plan; the row above the input follows it",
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
    for line in super::commands::KEYS {
        interface.say(line);
    }
    for command in super::commands::COMMANDS {
        let usage = format!("{} {}", command.name, command.arguments);
        interface.say(&format!(
            "{:<USAGE_WIDTH$}{}",
            usage.trim_end(),
            command.help
        ));
    }
    interface.say(&format!(
        "{:<USAGE_WIDTH$}start the skill NAME, with TEXT as its arguments",
        "/NAME [TEXT]"
    ));
    interface.say("");
    interface.say("type / for a list that narrows as you type · Tab completes, Enter runs");
    interface.say("wick -c continues the last conversation, wick -r ID a chosen one");
    interface.finished.push(String::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn habits_are_not_commands_and_point_to_ones_that_are() {
        for (name, _) in HABITS {
            assert!(super::super::commands::find(name).is_none(), "{name}");
        }
        assert!(habit("/redo").is_some_and(|hint| hint.contains("/rewind")));
        assert!(habit("/status").is_none());
    }
}
