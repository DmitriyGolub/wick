//! `/mcp`: the MCP servers and their state, the tools of one, and a restart.

use super::Interface;
use super::completion::Choice;
use super::state::Arguments;

const NAME_WIDTH: usize = 16;
const DESCRIPTION_WIDTH: usize = 70;

/// `/mcp` lists the servers, `/mcp NAME` its tools, `/mcp restart NAME` starts it again.
pub fn command(interface: &mut Interface, rest: Option<&str>) {
    let words: Vec<&str> = rest.unwrap_or_default().split_whitespace().collect();
    match words.as_slice() {
        [] => list(interface),
        ["restart", name] => restart(interface, name),
        [name] => tools(interface, name),
        _ => interface.say("/mcp, /mcp NAME or /mcp restart NAME"),
    }
}

/// The list under the input after `/mcp `: one row per server.
pub fn open_list(interface: &mut Interface) {
    let choices = interface
        .services
        .mcp
        .servers
        .statuses()
        .into_iter()
        .map(|status| Choice {
            name: status.name,
            hint: status.state,
        })
        .collect();
    interface.completion.index = 0;
    interface.completion.arguments = Some(Arguments {
        command: "/mcp",
        choices,
        searched: Vec::new(),
    });
}

fn list(interface: &mut Interface) {
    let statuses = interface.services.mcp.servers.statuses();
    let notes = interface.services.mcp.notes.clone();
    if statuses.is_empty() && notes.is_empty() {
        interface.say(&format!(
            "no MCP servers; [mcp.servers.NAME] in {} adds one",
            crate::paths::shown_config_file()
        ));
        return;
    }
    for status in statuses {
        interface.say(&format!("{:<NAME_WIDTH$}{}", status.name, status.state));
    }
    for note in notes {
        interface.say(&note);
    }
    interface.say("/mcp NAME lists its tools · /mcp restart NAME starts it again");
    interface.finished.push(String::new());
}

fn tools(interface: &mut Interface, name: &str) {
    let Some(tools) = interface.services.mcp.servers.tools_of(name) else {
        interface.say(&format!("no MCP server {name}; /mcp lists them"));
        return;
    };
    if tools.is_empty() {
        interface.say(&format!("{name} has no tools yet; /mcp shows its state"));
        return;
    }
    let widest = tools
        .iter()
        .map(|(tool, _)| tool.chars().count())
        .max()
        .unwrap_or(0);
    interface.say(&format!("{name} · {} tools", tools.len()));
    for (tool, description) in tools {
        let description = crate::text::first_line(&description, DESCRIPTION_WIDTH);
        interface.say(&format!("  {tool:<widest$}  {description}"));
    }
    interface.finished.push(String::new());
}

fn restart(interface: &mut Interface, name: &str) {
    match interface.services.mcp.servers.restart(name) {
        Ok(()) => interface.say(&format!(
            "restarting {name}; its tools come back with the next turn"
        )),
        Err(error) => interface.say(&error),
    }
}
