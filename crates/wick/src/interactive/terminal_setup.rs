//! `/terminal-setup [TERMINAL]`: makes Shift+Enter start a new line where the terminal does not
//! tell it from Enter. VS Code and Cursor get a key binding written, Alacritty one appended; the
//! others get the exact steps. The binding sends Ctrl+J, which wick reads as a new line.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::Interface;
use crate::paths::shown;

const ALACRITTY_BINDING: &str =
    "\n[[keyboard.bindings]]\nkey = \"Return\"\nmods = \"Shift\"\nchars = \"\\n\"\n";
const TERMINALS: &str = "vscode, cursor, iterm2, ghostty, wezterm, alacritty, kitty, apple";

/// The terminals `/terminal-setup` knows, by the name the user types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Terminal {
    VsCode,
    Cursor,
    Iterm,
    Ghostty,
    WezTerm,
    Alacritty,
    Kitty,
    Apple,
}

pub fn run(interface: &mut Interface, wanted: Option<&str>) {
    let terminal = match wanted {
        Some(name) => named(name),
        None => detected(),
    };
    let Some(terminal) = terminal else {
        interface.say(&format!(
            "which terminal is this? /terminal-setup NAME, one of {TERMINALS}"
        ));
        interface.say("everywhere: Ctrl+J, Alt+Enter or \\ then Enter start a new line");
        return;
    };
    for line in setup(terminal) {
        interface.say(&line);
    }
    interface.finished.push(String::new());
}

/// For `/doctor`: what to do when this terminal needs setting up for Shift+Enter.
pub fn advice_for(program: &str) -> Option<&'static str> {
    match program {
        "vscode" => Some("Shift+Enter needs a key binding here; /terminal-setup writes it"),
        "iTerm.app" => Some("Shift+Enter may send Enter here; /terminal-setup shows the fix"),
        "Apple_Terminal" => Some("Terminal.app has no Shift+Enter; use Option+Enter or Ctrl+J"),
        _ => None,
    }
}

fn named(name: &str) -> Option<Terminal> {
    let terminal = match name.to_lowercase().as_str() {
        "vscode" | "code" => Terminal::VsCode,
        "cursor" => Terminal::Cursor,
        "iterm" | "iterm2" => Terminal::Iterm,
        "ghostty" => Terminal::Ghostty,
        "wezterm" => Terminal::WezTerm,
        "alacritty" => Terminal::Alacritty,
        "kitty" => Terminal::Kitty,
        "apple" | "terminal" | "terminal.app" => Terminal::Apple,
        _ => return None,
    };
    Some(terminal)
}

fn detected() -> Option<Terminal> {
    let variable = |name: &str| std::env::var(name).unwrap_or_default();
    let cursor = std::env::var_os("CURSOR_TRACE_ID").is_some()
        || variable("VSCODE_GIT_ASKPASS_NODE").contains("Cursor");
    match variable("TERM_PROGRAM").as_str() {
        "vscode" if cursor => Some(Terminal::Cursor),
        "vscode" => Some(Terminal::VsCode),
        "iTerm.app" => Some(Terminal::Iterm),
        "ghostty" => Some(Terminal::Ghostty),
        "WezTerm" => Some(Terminal::WezTerm),
        "Apple_Terminal" => Some(Terminal::Apple),
        _ if variable("TERM") == "xterm-kitty" => Some(Terminal::Kitty),
        _ if std::env::var_os("ALACRITTY_SOCKET").is_some() => Some(Terminal::Alacritty),
        _ => None,
    }
}

fn setup(terminal: Terminal) -> Vec<String> {
    match terminal {
        Terminal::VsCode => editor_binding("Code", "VS Code"),
        Terminal::Cursor => editor_binding("Cursor", "Cursor"),
        Terminal::Alacritty => alacritty(),
        Terminal::Iterm => [
            "iTerm2: Settings → Profiles → Keys → Key Mappings → +",
            "  Keyboard Shortcut: Shift+Return · Action: Send Hex Code · 0a",
            "  then Shift+Enter starts a new line in wick",
        ]
        .map(str::to_owned)
        .to_vec(),
        Terminal::Ghostty | Terminal::Kitty => {
            vec!["this terminal reports Shift+Enter itself; nothing to set up".to_owned()]
        }
        Terminal::WezTerm => [
            "WezTerm: add to ~/.wezterm.lua, inside the config table:",
            "  config.enable_kitty_keyboard = true",
            "  then restart WezTerm; Shift+Enter starts a new line in wick",
        ]
        .map(str::to_owned)
        .to_vec(),
        Terminal::Apple => [
            "Terminal.app cannot tell Shift+Enter from Enter. Instead:",
            "  Settings → Profiles → Keyboard → Use Option as Meta key, then Option+Enter",
            "  or Ctrl+J, or \\ then Enter, start a new line",
        ]
        .map(str::to_owned)
        .to_vec(),
    }
}

fn vscode_binding() -> Value {
    json!({
        "key": "shift+enter",
        "command": "workbench.action.terminal.sendSequence",
        "args": { "text": "\n" },
        "when": "terminalFocus"
    })
}

/// VS Code and Cursor: the binding goes into the user's `keybindings.json`.
fn editor_binding(folder: &str, name: &str) -> Vec<String> {
    let Some(file) = keybindings_file(folder) else {
        return vec![format!("cannot find {name}'s settings folder")];
    };
    match add_binding(&file) {
        Ok(true) => vec![format!(
            "added Shift+Enter → new line to {}; it works in new {name} terminals",
            shown(&file)
        )],
        Ok(false) => vec![format!(
            "{} already binds Shift+Enter in the terminal",
            shown(&file)
        )],
        Err(problem) => vec![
            format!("{problem}; add this to {} yourself:", shown(&file)),
            format!("  {}", vscode_binding()),
        ],
    }
}

fn keybindings_file(folder: &str) -> Option<PathBuf> {
    let home = crate::paths::home()?;
    let user = if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else {
        home.join(".config")
    };
    Some(user.join(folder).join("User/keybindings.json"))
}

/// Adds the binding to the JSON list in `file`; false when one for Shift+Enter in the terminal
/// is there already. A file with comments is left alone, with an error that says so.
fn add_binding(file: &Path) -> Result<bool, String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut bindings: Vec<Value> = if text.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&text)
            .map_err(|_| "the file has comments or is not plain JSON".to_owned())?
    };
    let bound = bindings.iter().any(|binding| {
        binding["key"] == "shift+enter"
            && binding["when"]
                .as_str()
                .unwrap_or_default()
                .contains("terminal")
    });
    if bound {
        return Ok(false);
    }
    bindings.push(vscode_binding());
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("cannot create it: {error}"))?;
    }
    let pretty = serde_json::to_string_pretty(&bindings).unwrap_or_default();
    std::fs::write(file, pretty + "\n").map_err(|error| format!("cannot write it: {error}"))?;
    Ok(true)
}

fn alacritty() -> Vec<String> {
    let Some(home) = crate::paths::home() else {
        return vec!["no home folder".to_owned()];
    };
    let file = home.join(".config/alacritty/alacritty.toml");
    match append_alacritty(&file) {
        Ok(true) => vec![format!(
            "added Shift+Enter → new line to {}; Alacritty reloads it",
            shown(&file)
        )],
        Ok(false) => vec![format!("{} binds Shift+Return already", shown(&file))],
        Err(problem) => vec![
            format!("{problem}; add this to {} yourself:", shown(&file)),
            ALACRITTY_BINDING.trim().replace('\n', " · "),
        ],
    }
}

fn append_alacritty(file: &Path) -> Result<bool, String> {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    if text.contains("mods = \"Shift\"") && text.contains("\"Return\"") {
        return Ok(false);
    }
    if text.contains("[keyboard]") {
        return Err("the file has its own [keyboard] table".into());
    }
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|error| format!("cannot create it: {error}"))?;
    }
    std::fs::write(file, text + ALACRITTY_BINDING)
        .map_err(|error| format!("cannot write it: {error}"))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_vscode_binding_is_added_once_and_comments_are_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("User/keybindings.json");
        assert_eq!(add_binding(&file), Ok(true));
        assert_eq!(add_binding(&file), Ok(false));
        let saved: Vec<Value> =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(saved[0]["args"]["text"], "\n");
        std::fs::write(&file, "// mine\n[]").unwrap();
        assert!(add_binding(&file).unwrap_err().contains("comments"));
    }

    #[test]
    fn the_alacritty_binding_is_appended_once() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("alacritty.toml");
        std::fs::write(&file, "[font]\nsize = 13\n").unwrap();
        assert_eq!(append_alacritty(&file), Ok(true));
        assert_eq!(append_alacritty(&file), Ok(false));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("[font]") && text.contains("chars = \"\\n\""));
        assert_eq!(named("iTerm2"), Some(Terminal::Iterm));
        assert_eq!(named("nothing"), None);
    }
}
