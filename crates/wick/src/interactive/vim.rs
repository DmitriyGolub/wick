//! `/vim`: vim keys in the input on or off, kept for the next start.

use super::Interface;
use super::editor::Editor;
use crate::paths::Paths;

const FILE: &str = "vim";

pub fn toggle(interface: &mut Interface) {
    let on = !interface.editor.vim_on();
    interface.editor.set_vim(on);
    let state = Paths::detect().state;
    let saved = std::fs::create_dir_all(&state).and_then(|()| {
        if on {
            std::fs::write(state.join(FILE), "on")
        } else {
            std::fs::remove_file(state.join(FILE))
        }
    });
    if let Err(error) = saved {
        interface.say(&format!("cannot keep the choice: {error}"));
    }
    if on {
        interface
            .say("vim keys on: Esc for normal mode, where the prompt turns ❮ · i a A I o to type");
        interface
            .say("h l w b e 0 $ move · x dd dw cw cc D delete · p puts back · u undoes · /vim off");
    } else {
        interface.say("vim keys off");
    }
}

/// The editor with vim keys as the last `/vim` left them.
pub fn with_saved(mut editor: Editor) -> Editor {
    editor.set_vim(Paths::detect().state.join(FILE).is_file());
    editor
}
