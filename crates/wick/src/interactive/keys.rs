//! What each key does: answering a question first, editing the input otherwise.

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use wick_agent::bus::Answer;

use super::{Interface, commands};

pub fn handle(interface: &mut Interface, event: &Event) {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            if !answer_confirm(interface, key) && !answer_question(interface, key) {
                edit(interface, key);
            }
        }
        Event::Paste(text) => interface.editor.insert(text),
        _ => {}
    }
}

/// `y` or Enter does what `/undo` proposed, anything else leaves it.
fn answer_confirm(interface: &mut Interface, key: &KeyEvent) -> bool {
    if interface.confirm.is_none() {
        return false;
    }
    let accepted = matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter);
    commands::confirm(interface, accepted);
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
        KeyCode::Char('a' | 'A') => interface.answer(Answer::Always),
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
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let shift = key.modifiers.contains(KeyModifiers::SHIFT);
    let editor = &mut interface.editor;
    match key.code {
        KeyCode::Enter if shift || alt => editor.insert("\n"),
        KeyCode::Char('j') if control => editor.insert("\n"),
        KeyCode::Enter => interface.submit(),
        KeyCode::BackTab => interface.cycle_mode(),
        KeyCode::Esc if interface.turn_started.is_some() => interface.interrupt(),
        KeyCode::Char('c') if control => control_c(interface),
        KeyCode::Char('d') if control && editor.is_empty() && interface.turn_started.is_none() => {
            interface.quit = true;
        }
        KeyCode::Char('z') if control => interface.suspend(),
        KeyCode::Char('g') if control => super::external::edit_in_editor(interface),
        KeyCode::Char('r') if control => editor.search_back(),
        KeyCode::Char('v') if control => interface.paste_image(),
        KeyCode::Char('a') if control => editor.home(),
        KeyCode::Char('e') if control => editor.end(),
        KeyCode::Char('w') if control => editor.delete_word_before(),
        KeyCode::Char('u') if control => editor.delete_to_start(),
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
        KeyCode::Up => editor.history_back(),
        KeyCode::Down => editor.history_forward(),
        _ => {}
    }
}

/// Stops a running turn, clears typed text, or leaves when there is nothing to clear.
fn control_c(interface: &mut Interface) {
    if interface.turn_started.is_some() {
        interface.interrupt();
    } else if interface.editor.is_empty() {
        interface.quit = true;
    } else {
        interface.editor.clear();
    }
}
