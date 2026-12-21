//! Yes-or-no questions about something the user asked for: `y` or Enter does it, any other key
//! leaves it.

use std::path::PathBuf;

use crossterm::event::{KeyCode, KeyEvent};

use super::Interface;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// `# text`: add the line to this rule file.
    Remember { text: String, file: PathBuf },
    /// `/jobs`: stop this background command.
    StopJob(String),
}

impl Ask {
    pub fn question(&self) -> String {
        match self {
            Self::Remember { file, .. } => format!("add it to {}?", shown(file)),
            Self::StopJob(id) => format!("stop {id}?"),
        }
    }
}

/// `file` from the working folder when it is inside, else whole.
pub fn shown(file: &std::path::Path) -> String {
    std::env::current_dir()
        .ok()
        .and_then(|folder| file.strip_prefix(folder).ok().map(wick_tools::slashed))
        .unwrap_or_else(|| file.display().to_string())
}

/// The key that answers the open question; false when none is open.
pub fn answer(interface: &mut Interface, key: &KeyEvent) -> bool {
    let Some(ask) = interface.hints.asking.take() else {
        return false;
    };
    let accepted = matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter);
    match (ask, accepted) {
        (Ask::Remember { text, file }, true) => super::memory::remember(interface, &text, &file),
        (Ask::StopJob(id), true) => super::jobs_view::stop(interface, &id),
        (Ask::Remember { .. }, false) => interface.say("not added"),
        (Ask::StopJob(id), false) => interface.say(&format!("{id} left running")),
    }
    true
}
