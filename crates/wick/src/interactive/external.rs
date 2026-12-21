//! Ctrl+G: the input goes to `$VISUAL` or `$EDITOR`, and comes back when the editor closes.

use std::sync::atomic::Ordering;
use std::time::Duration;

use super::Interface;

const KEY_READER_SETTLE: Duration = Duration::from_millis(120);

pub fn edit_in_editor(interface: &mut Interface) {
    let text = interface.editor.expanded();
    if let Some(edited) = edit_text(interface, &text) {
        interface.editor.clear();
        interface.editor.insert(edited.trim_end());
    }
}

/// Opens `text` in the editor and returns it as saved; `None`, with a line saying why, when the
/// editor failed.
pub fn edit_text(interface: &mut Interface, text: &str) -> Option<String> {
    let editor = editor_command();
    let file = std::env::temp_dir().join(format!("wick-prompt-{}.md", std::process::id()));
    if std::fs::write(&file, text).is_err() {
        interface.say("cannot write a temporary file for the editor");
        return None;
    }
    let edited = match hand_over(interface, &editor, &file) {
        Ok(true) => std::fs::read_to_string(&file).ok(),
        Ok(false) => {
            interface.say("the editor exited with an error; nothing changed");
            None
        }
        Err(error) => {
            interface.say(&format!("cannot start {editor}: {error}"));
            None
        }
    };
    let _ = std::fs::remove_file(&file);
    edited
}

/// Opens `file` in the user's editor; true when the editor closed without an error.
pub fn open_file(interface: &mut Interface, file: &std::path::Path) -> bool {
    let editor = editor_command();
    match hand_over(interface, &editor, file) {
        Ok(true) => true,
        Ok(false) => {
            interface.say("the editor exited with an error");
            false
        }
        Err(error) => {
            interface.say(&format!("cannot start {editor}: {error}"));
            false
        }
    }
}

/// `$VISUAL`, else `$EDITOR`, else the system's plain editor.
fn editor_command() -> String {
    ["VISUAL", "EDITOR"]
        .iter()
        .find_map(|name| {
            std::env::var(name)
                .ok()
                .filter(|value| !value.trim().is_empty())
        })
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "notepad".into()
            } else {
                "vi".into()
            }
        })
}

/// Gives the terminal to `program` on `file` until it exits, then takes it back; whether the
/// program succeeded.
pub fn hand_over(
    interface: &mut Interface,
    program: &str,
    file: &std::path::Path,
) -> std::io::Result<bool> {
    interface
        .services
        .keys_paused
        .store(true, Ordering::Relaxed);
    std::thread::sleep(KEY_READER_SETTLE);
    interface.screen.close();
    super::terminal::pause();
    let status = open(program, file);
    super::terminal::resume();
    interface
        .services
        .keys_paused
        .store(false, Ordering::Relaxed);
    status
}

/// Runs the program through the shell, so values like `code --wait` work.
fn open(editor: &str, file: &std::path::Path) -> std::io::Result<bool> {
    let path = file.to_string_lossy();
    let status = if cfg!(windows) {
        std::process::Command::new("cmd")
            .args(["/C", &format!("{editor} \"{path}\"")])
            .status()?
    } else {
        std::process::Command::new("sh")
            .args(["-c", &format!("{editor} \"$1\""), "sh", &path])
            .status()?
    };
    Ok(status.success())
}
