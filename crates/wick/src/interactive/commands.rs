//! The `/` commands: one table that the list above the input, `/help` and the dispatch share.

use super::{Interface, assist, compaction, diff, models, permissions, remote, sessions, share};
use super::{directories, doctor, info, pr_comments, release, side, style, terminal_setup};
use super::{rewind, skills, status, undo, vim, workflows};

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

/// What follows the command's name: its first word, and the whole rest of the line.
pub struct Arguments<'line> {
    pub first: Option<&'line str>,
    pub rest: Option<&'line str>,
}

/// A `/` command: how it is typed, what it does, and the function that does it.
pub struct Command {
    pub name: &'static str,
    pub arguments: &'static str,
    pub help: &'static str,
    /// Other names that run it, left out of the lists.
    pub aliases: &'static [&'static str],
    /// It works on the session, so it waits while a turn has it.
    pub needs_session: bool,
    /// Alone, it opens a list under the input; the pick is echoed, not the bare command.
    pub opens_list: bool,
    pub run: Handler,
}

type Handler = fn(&mut Interface, &Arguments);

/// A command that works on the session.
const fn on_session(
    name: &'static str,
    arguments: &'static str,
    help: &'static str,
    run: Handler,
) -> Command {
    Command {
        name,
        arguments,
        help,
        aliases: &[],
        needs_session: true,
        opens_list: false,
        run,
    }
}

/// A command that runs at once, even during a turn.
const fn any_time(
    name: &'static str,
    arguments: &'static str,
    help: &'static str,
    run: Handler,
) -> Command {
    Command {
        needs_session: false,
        ..on_session(name, arguments, help, run)
    }
}

/// Every command, in the order `/help` and the list show them.
pub const COMMANDS: &[Command] = &[
    on_session("/new", "", "start a new conversation", |interface, _| {
        sessions::new_conversation(interface);
    }),
    Command {
        aliases: &["/reset"],
        ..on_session(
            "/clear",
            "",
            "clear the screen and start a new conversation",
            |interface, _| sessions::clear(interface),
        )
    },
    Command {
        opens_list: true,
        aliases: &["/sessions", "/continue"],
        ..on_session(
            "/resume",
            "[N]",
            "list earlier conversations here, or continue number N",
            |interface, arguments| sessions::resume(interface, arguments.first),
        )
    },
    Command {
        aliases: &["/branch"],
        ..on_session(
            "/fork",
            "[NAME]",
            "continue in a copy of this conversation; the original stays in /resume",
            |interface, arguments| sessions::fork(interface, arguments.rest),
        )
    },
    Command {
        opens_list: true,
        aliases: &["/checkpoint", "/timeline", "/restore"],
        ..on_session(
            "/rewind",
            "[N]",
            "pick an earlier prompt and go back: code, conversation or both",
            |interface, arguments| rewind::command(interface, arguments.rest),
        )
    },
    Command {
        opens_list: true,
        ..on_session(
            "/undo",
            "[N]",
            "take back the last N turns: messages and file changes; alone, as /rewind",
            |interface, arguments| undo::propose(interface, arguments.first),
        )
    },
    on_session(
        "/redo",
        "",
        "put back what the last /undo took, if nothing changed since",
        |interface, _| undo::redo(interface),
    ),
    Command {
        aliases: &["/compress", "/summarize"],
        ..on_session(
            "/compact",
            "[summary]",
            "fold older turns, keeping the words; summary has the model summarize",
            |interface, arguments| compaction::command(interface, arguments.first),
        )
    },
    Command {
        opens_list: true,
        aliases: &["/models"],
        ..on_session(
            "/model",
            "[TEXT]",
            "list the models, or switch to a number, a name or the one TEXT matches",
            |interface, arguments| models::command(interface, arguments.first),
        )
    },
    on_session(
        "/plan",
        "[TASK]",
        "plan without changing anything; with a task, plan it; alone again to go back",
        |interface, arguments| match arguments.rest {
            Some(task) => interface.plan_task(task),
            None => interface.toggle_plan(),
        },
    ),
    on_session(
        "/mode",
        "[MODE]",
        "show the mode, or switch to ask, auto-edit, plan or yolo",
        |interface, arguments| interface.mode_command(arguments.first),
    ),
    Command {
        aliases: &["/allowed-tools", "/approvals"],
        ..on_session(
            "/permissions",
            "[rm N]",
            "the mode and every rule with its source; rm N takes back a grant",
            |interface, arguments| permissions::command(interface, arguments.rest),
        )
    },
    on_session(
        "/init",
        "",
        "let the model study the project and write or update AGENTS.md",
        |interface, _| assist::init(interface),
    ),
    on_session(
        "/diff",
        "[N]",
        "the files this conversation changed, or git's changes; N is a page",
        |interface, arguments| diff::show(interface, arguments.first),
    ),
    Command {
        aliases: &["/code-review"],
        ..on_session(
            "/review",
            "[BRANCH]",
            "review uncommitted changes, or the branch against BRANCH, read-only",
            |interface, arguments| assist::review(interface, arguments.first),
        )
    },
    on_session(
        "/security-review",
        "[BRANCH]",
        "review the changes for security problems only, read-only",
        |interface, arguments| assist::security_review(interface, arguments.first),
    ),
    any_time(
        "/pr-comments",
        "[PR]",
        "fetch the pull request's review comments with gh and give them to the model",
        |interface, arguments| pr_comments::fetch(interface, arguments.first),
    ),
    Command {
        opens_list: true,
        ..on_session(
            "/workflows",
            "[NAME [TEXT]]",
            "list the workflows to pick one, or run NAME: its steps run as subagents",
            |interface, arguments| workflows::command(interface, arguments.rest),
        )
    },
    Command {
        aliases: &["/side"],
        ..on_session(
            "/btw",
            "QUESTION",
            "ask aside: answered from the conversation, kept out of it",
            |interface, arguments| side::ask(interface, arguments.rest),
        )
    },
    Command {
        aliases: &["/directory", "/dir"],
        ..on_session(
            "/add-dir",
            "[PATH]",
            "let the model read and change another folder this session",
            |interface, arguments| directories::add(interface, arguments.rest),
        )
    },
    on_session(
        "/effort",
        "[LEVEL]",
        "how hard the model thinks: low, medium, high, off or default",
        |interface, arguments| status::effort(interface, arguments.first),
    ),
    Command {
        aliases: &["/about"],
        ..any_time(
            "/status",
            "",
            "model, provider, context, cost, cache, sandbox, MCP and the session",
            |interface, _| status::status(interface),
        )
    },
    Command {
        aliases: &["/cost", "/stats"],
        ..any_time(
            "/usage",
            "",
            "tokens, cache, cost, turns, time and lines changed",
            |interface, _| super::context::usage(interface),
        )
    },
    on_session(
        "/context",
        "",
        "what fills the context window, part by part",
        |interface, _| super::context::show(interface),
    ),
    Command {
        opens_list: true,
        aliases: &["/bashes", "/tasks", "/ps"],
        ..any_time(
            "/jobs",
            "[ID|stop ID]",
            "commands running in the background: output and stop",
            |interface, arguments| super::jobs_view::command(interface, arguments.rest),
        )
    },
    Command {
        aliases: &["/mcps"],
        ..any_time(
            "/mcp",
            "[NAME|restart NAME]",
            "MCP servers and their state, the tools of one, a restart",
            |interface, arguments| super::mcp_view::command(interface, arguments.rest),
        )
    },
    Command {
        aliases: &["/memories"],
        ..on_session(
            "/memory",
            "[N]",
            "the rule files in the prompt; N opens one in $EDITOR",
            |interface, arguments| super::memory::command(interface, arguments.first),
        )
    },
    Command {
        opens_list: true,
        aliases: &["/auth", "/connect"],
        ..on_session(
            "/login",
            "[PROVIDER]",
            "add a provider's key, or wait for a local server, then pick a model",
            |interface, arguments| super::onboarding::command(interface, arguments.first),
        )
    },
    Command {
        opens_list: true,
        ..any_time(
            "/logout",
            "[PROVIDER]",
            "forget a saved key",
            |interface, arguments| super::onboarding::logout(interface, arguments.first),
        )
    },
    any_time(
        "/editor",
        "",
        "write the message in $EDITOR, as Ctrl+G does",
        |interface, _| super::external::edit_in_editor(interface),
    ),
    on_session(
        "/open",
        "[FILE|URL]",
        "open a file or address from the last answer; alone, pick from a list",
        |interface, arguments| super::open::command(interface, arguments.rest.unwrap_or_default()),
    ),
    on_session(
        "/copy",
        "",
        "copy the last answer to the clipboard",
        |interface, _| share::copy(interface),
    ),
    Command {
        aliases: &["/share", "/export-session"],
        ..on_session(
            "/export",
            "[FILE]",
            "save the conversation as Markdown, wick-ID.md by default",
            |interface, arguments| share::export(interface, arguments.rest),
        )
    },
    on_session(
        "/rename",
        "NAME",
        "name this conversation in /resume",
        |interface, arguments| share::rename(interface, arguments.rest),
    ),
    Command {
        aliases: &["/footer"],
        ..any_time(
            "/statusline",
            "[ITEM|WHAT|COMMAND|claude|off]",
            "the footer: pick its items, or a script the model writes, yours or Claude Code's",
            |interface, arguments| super::statusline::command(interface, arguments.rest),
        )
    },
    Command {
        aliases: &["/settings"],
        ..any_time(
            "/config",
            "[NAME]",
            "theme, notifications, start mode, effort, compaction, footer; saved for you",
            |interface, arguments| super::settings::config(interface, arguments.rest),
        )
    },
    Command {
        aliases: &["/themes"],
        ..any_time(
            "/theme",
            "[NAME]",
            "colors: auto, dark, light, ansi, dark-colorblind, light-colorblind",
            |interface, arguments| super::settings::theme(interface, arguments.first),
        )
    },
    any_time(
        "/skills",
        "",
        "the skills and commands found here and in your home folder",
        |interface, _| skills::list(interface),
    ),
    Command {
        aliases: &["/rc", "/remote-control"],
        ..any_time(
            "/remote",
            "[off|unpair]",
            "drive this session from Telegram; off stops it, unpair forgets the chat",
            |interface, arguments| remote::command(interface, arguments.first),
        )
    },
    on_session(
        "/output-style",
        "[STYLE]",
        "answers default, concise, explanatory or learning; the choice is kept",
        |interface, arguments| style::command(interface, arguments.first),
    ),
    any_time(
        "/vim",
        "",
        "vim keys in the input, on or off",
        |interface, _| {
            vim::toggle(interface);
        },
    ),
    any_time(
        "/terminal-setup",
        "[TERMINAL]",
        "make Shift+Enter start a new line in this terminal",
        |interface, arguments| terminal_setup::run(interface, arguments.first),
    ),
    Command {
        aliases: &["/subagents"],
        ..any_time(
            "/agents",
            "",
            "the subagent the model can start, and agent files found",
            |interface, _| info::agents(interface),
        )
    },
    any_time(
        "/hooks",
        "",
        "the hooks that run, by event, and where they come from",
        |interface, _| info::hooks(interface),
    ),
    Command {
        aliases: &["/checkup"],
        ..any_time(
            "/doctor",
            "",
            "check the config, keys, model server, sandbox, terminal, git and version",
            |interface, _| doctor::run(interface),
        )
    },
    any_time(
        "/privacy",
        "",
        "what wick sends where, and what stays on this machine",
        |interface, _| info::privacy(interface),
    ),
    Command {
        aliases: &["/changelog"],
        ..any_time(
            "/release-notes",
            "",
            "what is new in this version",
            |interface, _| release::notes(interface),
        )
    },
    Command {
        aliases: &["/update"],
        ..any_time(
            "/upgrade",
            "[run]",
            "how to update wick; run updates it now",
            |interface, arguments| release::upgrade(interface, arguments.first),
        )
    },
    Command {
        aliases: &["/bug"],
        ..any_time(
            "/feedback",
            "[TEXT]",
            "open a GitHub issue with the version and system, never the conversation",
            |interface, arguments| release::feedback(interface, arguments.rest),
        )
    },
    Command {
        aliases: &["/?"],
        ..any_time("/help", "", "keys and commands", |interface, _| {
            super::help::help(interface);
        })
    },
    Command {
        aliases: &["/exit", "/q"],
        ..any_time("/quit", "", "leave (Ctrl+D also works)", |interface, _| {
            interface.quit = true;
        })
    },
];

/// The command `name` runs, by its name or an alias.
pub fn find(name: &str) -> Option<&'static Command> {
    COMMANDS
        .iter()
        .find(|command| command.name == name || command.aliases.contains(&name))
}

/// Runs a `/` line: a command, else a skill of that name.
pub fn run(interface: &mut Interface, line: &str) {
    let (name, rest) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(name, rest)| (name, rest.trim()));
    let Some(command) = find(name) else {
        if !skills::start(interface, line) {
            let unknown = super::help::habit(name)
                .map_or_else(|| interface.unknown_command(name), str::to_owned);
            interface.say(&unknown);
        }
        return;
    };
    if command.needs_session && interface.session.is_none() {
        interface.say("wait for the turn to end");
        return;
    }
    let arguments = Arguments {
        first: rest.split_whitespace().next(),
        rest: Some(rest).filter(|rest| !rest.is_empty()),
    };
    (command.run)(interface, &arguments);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_and_alias_has_one_entry() {
        let mut names: Vec<&str> = COMMANDS
            .iter()
            .flat_map(|command| {
                std::iter::once(command.name).chain(command.aliases.iter().copied())
            })
            .collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
        assert!(names.iter().all(|name| name.starts_with('/')));
        assert_eq!(find("/q").map(|command| command.name), Some("/quit"));
        assert!(find("/nothing").is_none());
    }

    #[test]
    fn commands_that_open_a_list_alone_are_marked() {
        let marked: Vec<&str> = COMMANDS
            .iter()
            .filter(|command| command.opens_list)
            .map(|command| command.name)
            .collect();
        assert_eq!(
            marked,
            [
                "/resume",
                "/rewind",
                "/undo",
                "/model",
                "/workflows",
                "/jobs",
                "/login",
                "/logout"
            ]
        );
    }
}
