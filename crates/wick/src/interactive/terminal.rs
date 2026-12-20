//! Terminal modes the interface turns on and off: raw input, bracketed paste and, where the
//! terminal has it, the kitty keyboard protocol, which tells Shift+Enter from Enter.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};

static ENHANCED: AtomicBool = AtomicBool::new(false);

/// A turn at least this long ends with a desktop notification (OSC 9), for a user who looked away.
pub const NOTIFY_AFTER: Duration = Duration::from_secs(30);

/// Raw mode, bracketed paste and the keyboard protocol; false when raw mode is not available.
/// The protocol is asked for without a query first, as Codex does: a query waits up to two
/// seconds on a terminal that does not answer, and terminals without the protocol ignore it.
pub fn enter() -> bool {
    if enable_raw_mode().is_err() {
        return false;
    }
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    ENHANCED.store(true, Ordering::Relaxed);
    resume_keyboard();
    true
}

pub fn leave() {
    pause_keyboard();
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    let _ = disable_raw_mode();
}

/// Back to plain keys and cooked input, for an editor that runs in this terminal.
pub fn pause() {
    pause_keyboard();
    let _ = disable_raw_mode();
}

pub fn resume() {
    let _ = enable_raw_mode();
    resume_keyboard();
}

fn pause_keyboard() {
    if ENHANCED.load(Ordering::Relaxed) {
        let _ = execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
}

fn resume_keyboard() {
    if ENHANCED.load(Ordering::Relaxed) {
        let _ = execute!(
            std::io::stdout(),
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        );
    }
}

/// A desktop notification where the terminal shows OSC 9 (`iTerm2`, Ghostty, `WezTerm`,
/// Windows Terminal); other terminals ignore it.
pub fn notify(text: &str) {
    use std::io::Write as _;
    let mut stdout = std::io::stdout();
    let _ = write!(stdout, "\x1b]9;{text}\x07");
    let _ = stdout.flush();
}
