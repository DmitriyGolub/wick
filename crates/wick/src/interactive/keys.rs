//! What each key does: answering a question first, editing the input otherwise.

use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use wick_agent::bus::Answer;

use super::{Interface, undo};

/// How long a first Ctrl+C or Ctrl+D on empty input waits for the second one.
pub const QUIT_WINDOW: Duration = Duration::from_secs(2);

/// A key that waits for the next one: Ctrl+X before Ctrl+E, or a first press to quit.
#[derive(Debug, Clone, Copy)]
pub enum Pending {
    ControlX,
    Quit { key: &'static str, at: Instant },
}

pub fn handle(interface: &mut Interface, event: &Event) {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            if !answer_confirm(interface, key) && !answer_question(interface, key) {
                let before = interface.editor.text();
                edit(interface, key);
                if interface.editor.text() != before {
                    interface.completion.index = 0;
                }
                interface.refresh_mentions();
                interface.refresh_arguments();
            }
            if interface.editor.is_empty() {
                interface.hints.undone_prompt = false;
            }
        }
        Event::Paste(text) => interface.editor.paste(text),
        _ => {}
    }
}

/// `y` or Enter does what `/undo` proposed, anything else leaves it.
fn answer_confirm(interface: &mut Interface, key: &KeyEvent) -> bool {
    if interface.confirm.is_none() {
        return false;
    }
    let accepted = matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter);
    undo::confirm(interface, accepted);
    true
}

/// Keys for a pending approval: `y`, `a`, `n` then a reason, `Esc` to stop.
fn answer_question(interface: &mut Interface, key: &KeyEvent) -> bool {
    let Some(approval) = &mut interface.approval else {
        return false;
    };
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    if key.code == KeyCode::Esc || (control && key.code == KeyCode::Char('c')) {
        interface.editor.clear();
        interface.interrupt();
        return true;
    }
    if approval.asking_reason {
        if key.code == KeyCode::Enter {
            let reason = interface.editor.submit();
            interface.answer(Answer::No { reason });
            return true;
        }
        return false;
    }
    match key.code {
        KeyCode::Char('y' | 'Y') | KeyCode::Enter => interface.answer(Answer::Yes),
        KeyCode::Char('a' | 'A') if !approval.preview.unsandboxed => {
            interface.answer(Answer::Always);
        }
        KeyCode::Char('n' | 'N') => {
            approval.asking_reason = true;
            interface.editor.clear();
        }
        _ => {}
    }
    true
}

/// Keys while Ctrl+R searches the history: typing narrows, Ctrl+R goes further back, Enter
/// takes the entry, Esc leaves the input as it was.
fn search(interface: &mut Interface, key: &KeyEvent) -> bool {
    let editor = &mut interface.editor;
    if !editor.is_searching() {
        return false;
    }
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    match key.code {
        KeyCode::Char('r') if control => editor.search_back(),
        KeyCode::Char('c' | 'g') if control => editor.search_end(false),
        KeyCode::Esc => editor.search_end(false),
        KeyCode::Char(character) if !control => editor.search_type(&character.to_string()),
        KeyCode::Backspace => editor.search_backspace(),
        _ => editor.search_end(true),
    }
    true
}

fn edit(interface: &mut Interface, key: &KeyEvent) {
    if search(interface, key) || interface.complete(key) {
        return;
    }
    let pending = interface.pending.take();
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    if matches!(pending, Some(Pending::ControlX)) && control && key.code == KeyCode::Char('e') {
        super::external::edit_in_editor(interface);
    } else if !command(interface, key, pending) {
        edit_text(&mut interface.editor, key);
    }
}

/// Keys that act on the interface rather than on the text; false when `key` is not one.
fn command(interface: &mut Interface, key: &KeyEvent, pending: Option<Pending>) -> bool {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let idle = interface.turn.started.is_none();
    match key.code {
        KeyCode::Enter if shift || alt => interface.editor.insert("\n"),
        KeyCode::Enter if interface.editor.newline_after_backslash() => {}
        KeyCode::Enter if interface.hints.plan_offer && interface.editor.is_empty() => {
            interface.carry_out_plan();
        }
        KeyCode::Enter => interface.submit(),
        KeyCode::BackTab => interface.cycle_mode(),
        KeyCode::Esc if !idle => interface.interrupt(),
        KeyCode::Char('c') if control => control_c(interface, pending),
        KeyCode::Char('d') if control && interface.editor.is_empty() => {
            if idle {
                press_to_quit(interface, "Ctrl+D", pending);
            }
        }
        KeyCode::Char('z') if control => interface.suspend(),
        KeyCode::Char('g') if control => super::external::edit_in_editor(interface),
        KeyCode::Char('x') if control => interface.pending = Some(Pending::ControlX),
        KeyCode::Char('l') if control => interface.screen.clear(),
        KeyCode::Char('v') if control => interface.paste_image(),
        _ => return false,
    }
    true
}

fn edit_text(editor: &mut super::editor::Editor, key: &KeyEvent) {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    match key.code {
        KeyCode::Char('j') if control => editor.insert("\n"),
        KeyCode::Char('r') if control => editor.search_back(),
        KeyCode::Char('a') if control => editor.home(),
        KeyCode::Char('e') if control => editor.end(),
        KeyCode::Char('w') if control => editor.delete_word_before(),
        KeyCode::Char('u') if control => editor.delete_to_start(),
        KeyCode::Char('k') if control => editor.delete_to_end(),
        KeyCode::Char('y') if control => editor.yank(),
        KeyCode::Char('d') if control => editor.delete(),
        KeyCode::Char('d') if alt => editor.delete_word_after(),
        KeyCode::Backspace if alt => editor.delete_word_before(),
        KeyCode::Left if alt || control => editor.word_left(),
        KeyCode::Right if alt || control => editor.word_right(),
        KeyCode::Char('b') if alt => editor.word_left(),
        KeyCode::Char('f') if alt => editor.word_right(),
        KeyCode::Char(character) if !control => editor.insert(&character.to_string()),
        KeyCode::Backspace => editor.backspace(),
        KeyCode::Delete => editor.delete(),
        KeyCode::Left => editor.left(),
        KeyCode::Right => editor.right(),
        KeyCode::Home => editor.home(),
        KeyCode::End => editor.end(),
        KeyCode::Up if !editor.line_up() => editor.history_back(),
        KeyCode::Down if !editor.line_down() => editor.history_forward(),
        _ => {}
    }
}

/// Stops a running turn, clears typed text, or on empty input leaves after a second press.
fn control_c(interface: &mut Interface, pending: Option<Pending>) {
    if interface.turn.started.is_some() {
        interface.interrupt();
    } else if interface.editor.is_empty() {
        press_to_quit(interface, "Ctrl+C", pending);
    } else {
        interface.editor.clear();
    }
}

/// The first press only shows a hint; a second one within `QUIT_WINDOW` leaves.
fn press_to_quit(interface: &mut Interface, key: &'static str, pending: Option<Pending>) {
    if matches!(pending, Some(Pending::Quit { at, .. }) if at.elapsed() < QUIT_WINDOW) {
        interface.quit = true;
    } else {
        interface.pending = Some(Pending::Quit {
            key,
            at: Instant::now(),
        });
    }
}
