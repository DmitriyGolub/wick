//! Keys for the panel: ↓ on an empty input moves into it, ↑ ↓ pick a row, Enter shows that
//! agent, `x` stops it, Esc goes back to main. Ctrl+X Ctrl+K stops every agent, and Ctrl+B
//! sends the running command to the background.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::Key;
use super::rows::rows;
use crate::interactive::Interface;
use crate::interactive::keys::Pending;

/// Handles `key` when it is the panel's; false leaves it to the input.
pub fn key(interface: &mut Interface, key: &KeyEvent) -> bool {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    if control && key.code == KeyCode::Char('b') {
        return background(interface);
    }
    if control
        && key.code == KeyCode::Char('k')
        && matches!(interface.pending, Some(Pending::ControlX))
    {
        interface.pending = None;
        stop_all(interface);
        return true;
    }
    if interface.agents.focus.is_some() {
        return focused(interface, key);
    }
    match key.code {
        KeyCode::Esc if interface.agents.viewing.is_some() => {
            interface.agents.viewing = None;
            true
        }
        KeyCode::Down if may_enter(interface) && key.modifiers.is_empty() => {
            let rows = rows(interface);
            let viewed = rows
                .iter()
                .position(|row| row.key.is_some() && row.key == interface.agents.viewing);
            interface.agents.focus = Some(viewed.unwrap_or(1).min(rows.len() - 1));
            true
        }
        _ => false,
    }
}

/// ↓ moves into the panel only from an empty input with no list open, and only when the
/// panel shows more than main.
fn may_enter(interface: &Interface) -> bool {
    interface.editor.is_empty()
        && !interface.editor.is_searching()
        && interface.completion.arguments.is_none()
        && interface.choices().is_empty()
        && rows(interface).len() > 1
}

/// Keys while a row is selected; any other key leaves the panel and goes to the input.
fn focused(interface: &mut Interface, key: &KeyEvent) -> bool {
    let rows = rows(interface);
    let selected = interface.agents.focus.unwrap_or(0).min(rows.len() - 1);
    let picked = rows.get(selected).and_then(|row| row.key.clone());
    match key.code {
        KeyCode::Up if selected == 0 => interface.agents.focus = None,
        KeyCode::Up => interface.agents.focus = Some(selected - 1),
        KeyCode::Down => interface.agents.focus = Some((selected + 1).min(rows.len() - 1)),
        KeyCode::Enter => {
            interface.agents.viewing = picked;
            interface.agents.focus = None;
        }
        KeyCode::Char('x') if key.modifiers.is_empty() => {
            if let Some(picked) = picked {
                stop(interface, &picked);
            }
        }
        KeyCode::Esc => interface.agents.focus = None,
        _ => {
            interface.agents.focus = None;
            return false;
        }
    }
    true
}

/// `x`: stops one agent with its own flag, or one background command.
fn stop(interface: &mut Interface, key: &Key) {
    if let Key::Job(id) = key {
        super::super::jobs_view::stop(interface, id);
        return;
    }
    let Some(entry) = interface.agents.entry(key) else {
        return;
    };
    let name = entry.name.clone();
    match (&entry.stop, entry.is_running()) {
        (Some(stop), true) => {
            stop.stop();
            interface.say(&format!("stopping {name}"));
        }
        _ => interface.say(&format!("{name} is not running")),
    }
}

/// Ctrl+X Ctrl+K: every subagent and workflow step stops; background commands go on.
fn stop_all(interface: &mut Interface) {
    let stopped = interface.agents.stop_all();
    let text = match stopped {
        0 => "no agents are running".to_owned(),
        1 => "stopping 1 agent".to_owned(),
        count => format!("stopping {count} agents"),
    };
    interface.say(&text);
}

/// Ctrl+B while a command runs: it goes on as a background job and the turn moves on.
fn background(interface: &mut Interface) -> bool {
    let runs_bash = interface
        .turn
        .running_tool
        .as_ref()
        .is_some_and(|(name, _)| name == "bash");
    if runs_bash {
        interface.services.jobs.ask_background();
    }
    runs_bash
}
