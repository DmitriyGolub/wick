//! What each key does: answering a question first, editing the input otherwise.

use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use super::{Interface, undo};

/// How long a first Ctrl+C or Ctrl+D on empty input waits for the second one.
pub const QUIT_WINDOW: Duration = Duration::from_secs(2);
/// How long a first Esc on a draft waits for the second one that clears it.
pub const CLEAR_WINDOW: Duration = Duration::from_secs(1);
/// Narrower than this, the `?` keys panel is one column.
const TWO_COLUMNS_WIDTH: usize = 70;

/// A key that waits for the next one: Ctrl+X before Ctrl+E, a first press to quit, or a first
/// Esc to clear the input.
#[derive(Debug, Clone, Copy)]
pub enum Pending {
    ControlX,
    Quit {
        key: &'static str,
        at: Instant,
    },
    Clear {
        at: Instant,
    },
    /// A first Esc on an empty input; a second one opens the rewind list.
    Escape(Instant),
}

pub fn handle(interface: &mut Interface, event: &Event) {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => {
            if toggle_keys(interface, key) {
                return;
            }
            if !answer_confirm(interface, key)
                && !super::approval::answer_question(interface, key)
                && !interface.answer_plan(key)
                && !super::asks::answer(interface, key)
                && !cancel_login(interface, key)
                && !super::agents_panel::key(interface, key)
            {
                let before = interface.editor.text();
                command_over_restored_prompt(interface, key);
                edit(interface, key);
                if interface.editor.text() != before {
                    interface.completion.index = 0;
                }
                if let Some(index) = interface.completion.reopened_at.take() {
                    interface.completion.index = index;
                }
                interface.refresh_mentions();
                interface.refresh_arguments();
            }
            if interface.hints.undone_prompt.as_ref() != Some(&interface.editor.text()) {
                interface.hints.undone_prompt = None;
            }
        }
        Event::Paste(text) => interface.paste_text(text),
        _ => {}
    }
}

/// `?` on an empty input shows the keys; the next key hides them and does what it always does,
/// so a second `?` types one.
fn toggle_keys(interface: &mut Interface, key: &KeyEvent) -> bool {
    let question = key.code == KeyCode::Char('?')
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    if interface.completion.keys_shown {
        interface.completion.keys_shown = false;
        return false;
    }
    let free = interface.editor.is_empty()
        && !interface.editor.is_searching()
        && interface.approval.is_none()
        && interface.confirm.is_none();
    interface.completion.keys_shown = question && free;
    interface.completion.keys_shown
}

/// The `?` panel: every key from `/help`, in two columns when the terminal is wide enough.
pub fn panel_lines(width: usize) -> Vec<String> {
    let keys: Vec<&str> = super::commands::KEYS
        .iter()
        .flat_map(|line| line.split(" · "))
        .collect();
    if width < TWO_COLUMNS_WIDTH {
        return keys.iter().map(|key| format!("  {key}")).collect();
    }
    let column = width / 2 - 2;
    let half = keys.len().div_ceil(2);
    let (left, right) = keys.split_at(half);
    left.iter()
        .enumerate()
        .map(|(index, key)| {
            let other = right.get(index).copied().unwrap_or_default();
            let shown: String = key.chars().take(column).collect();
            let pad = column.saturating_sub(shown.chars().count());
            format!("  {shown}{}  {other}", " ".repeat(pad))
        })
        .collect()
}

/// Keys for a question that waits: `y` or Enter for `/undo`, the list for a rewind.
fn answer_confirm(interface: &mut Interface, key: &KeyEvent) -> bool {
    undo::answer(interface, key)
}

/// `/` typed into the prompt `/undo` or `/rewind` put back, still untouched: a command takes its
/// place, so `/redo` runs instead of being sent glued to the prompt.
fn command_over_restored_prompt(interface: &mut Interface, key: &KeyEvent) {
    let slash = key.code == KeyCode::Char('/')
        && !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    if slash && interface.hints.undone_prompt.take().is_some() {
        interface.editor.clear();
    }
}

/// Esc or Ctrl+C while `/login` asks for a key: stops asking.
fn cancel_login(interface: &mut Interface, key: &KeyEvent) -> bool {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    let stops = key.code == KeyCode::Esc || (control && key.code == KeyCode::Char('c'));
    if interface.hints.login.is_none() || !stops {
        return false;
    }
    super::onboarding::cancel(interface);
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
    if search(interface, key) || interface.complete(key) || interface.editor.vim_key(key) {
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
        KeyCode::Enter => interface.submit(),
        KeyCode::BackTab => interface.cycle_mode(),
        KeyCode::Esc if !idle => interface.interrupt(),
        KeyCode::Esc if !interface.editor.is_empty() => escape_twice(interface, pending),
        KeyCode::Up
            if !interface.queued.is_empty() && !control && interface.editor.on_first_line() =>
        {
            pull_back_queued(interface);
        }
        KeyCode::Esc if interface.editor.is_empty() => match pending {
            Some(Pending::Escape(at)) if at.elapsed() < CLEAR_WINDOW => {
                super::rewind::open_list(interface);
            }
            _ => interface.pending = Some(Pending::Escape(Instant::now())),
        },
        KeyCode::Char('o') if control => super::pager::open(interface),
        KeyCode::Char('t') if alt => interface.toggle_thinking(),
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
        KeyCode::Char('t') if control => super::plan_view::toggle(interface),
        KeyCode::Char('v') if control => interface.paste_image(),
        _ => return false,
    }
    true
}

fn edit_text(editor: &mut super::editor::Editor, key: &KeyEvent) {
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    match key.code {
        KeyCode::Char('_' | '7' | '-') if control => editor.undo(),
        KeyCode::Char('z') if alt => editor.undo(),
        KeyCode::Char('p') if control => editor.history_back(),
        KeyCode::Char('n') if control => editor.history_forward(),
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
        interface.editor.clear_to_history();
    }
}

/// A first Esc on a draft only shows a hint; a second one within `CLEAR_WINDOW` clears it,
/// keeping it for ↑.
fn escape_twice(interface: &mut Interface, pending: Option<Pending>) {
    if matches!(pending, Some(Pending::Clear { at }) if at.elapsed() < CLEAR_WINDOW) {
        interface.editor.clear_to_history();
    } else {
        interface.pending = Some(Pending::Clear { at: Instant::now() });
    }
}

/// ↑ on the first line while messages wait: the newest one comes back into the input to edit,
/// and Enter queues it again.
fn pull_back_queued(interface: &mut Interface) {
    if let Some(text) = interface.queued.pop() {
        interface.editor.put_before(&text);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_panel_holds_every_key_in_two_columns_when_wide() {
        let count = super::super::commands::KEYS
            .iter()
            .map(|line| line.split(" · ").count())
            .sum::<usize>();
        assert_eq!(panel_lines(60).len(), count);
        let wide = panel_lines(120);
        assert_eq!(wide.len(), count.div_ceil(2));
        assert!(wide[0].starts_with("  Enter sends") && wide[0].contains("   "));
        let joined = wide.join("\n");
        assert!(joined.contains("Ctrl+V or a pasted picture path adds an image"));
    }
}
