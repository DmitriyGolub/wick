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

/// The xterm title stack: push the title the shell had, then pop it back after an empty title,
/// so terminals without the stack drop wick's title too.
const SAVE_TITLE: &str = "\x1b[22;0t";
const RESTORE_TITLE: &str = "\x1b]2;\x07\x1b[23;0t";

static ENHANCED: AtomicBool = AtomicBool::new(false);

/// How long the interface has to wind down after SIGTERM or SIGHUP before the terminal is
/// restored from the signal thread.
#[cfg(unix)]
const SIGNAL_GRACE: Duration = Duration::from_secs(2);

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
    write_now(SAVE_TITLE);
    ENHANCED.store(true, Ordering::Relaxed);
    resume_keyboard();
    true
}

pub fn leave() {
    pause_keyboard();
    write_now(RESTORE_TITLE);
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    let _ = disable_raw_mode();
}

/// Ctrl+Z: gives the terminal back to the shell, stops the process with SIGTSTP and takes the
/// terminal again when the shell continues it.
#[cfg(unix)]
pub fn suspend() {
    leave();
    let _ = signal_hook::low_level::raise(signal_hook::consts::SIGTSTP);
    let _ = enable_raw_mode();
    let _ = execute!(std::io::stdout(), EnableBracketedPaste);
    write_now(SAVE_TITLE);
    resume_keyboard();
}

#[cfg(not(unix))]
pub fn suspend() {}

/// SIGTERM and SIGHUP call `on_signal`, which ends the interface the usual way; if it has not
/// finished after a grace period, the terminal is restored here and the process exits.
#[cfg(unix)]
pub fn watch_signals(on_signal: impl Fn(i32) + Send + 'static) {
    use signal_hook::consts::{SIGHUP, SIGTERM};
    let Ok(mut signals) = signal_hook::iterator::Signals::new([SIGTERM, SIGHUP]) else {
        return;
    };
    std::thread::spawn(move || {
        if let Some(signal) = signals.forever().next() {
            on_signal(signal);
            std::thread::sleep(SIGNAL_GRACE);
            leave();
            std::process::exit(128 + signal);
        }
    });
}

#[cfg(not(unix))]
pub fn watch_signals(_on_signal: impl Fn(i32) + Send + 'static) {}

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
/// kitty, Windows Terminal); a bell elsewhere, which most terminals turn into a mark or a sound.
pub fn notify(text: &str) {
    if shows_notifications() {
        write_now(&format!("\x1b]9;{text}\x07"));
    } else {
        write_now("\x07");
    }
}

fn shows_notifications() -> bool {
    let program = std::env::var("TERM_PROGRAM").unwrap_or_default();
    let term = std::env::var("TERM").unwrap_or_default();
    ["iTerm.app", "WezTerm", "ghostty"].contains(&program.as_str())
        || term.contains("kitty")
        || term.contains("ghostty")
        || std::env::var_os("WT_SESSION").is_some()
}

/// The window title (OSC 2); the title from before is saved on `enter` and back on `leave`.
pub fn set_title(text: &str) {
    write_now(&format!("\x1b]2;{text}\x07"));
}

/// Asks the terminal to put base64 `encoded` text on the clipboard (OSC 52), which reaches the
/// local clipboard over SSH too.
pub fn set_clipboard(encoded: &str) {
    write_now(&format!("\x1b]52;c;{encoded}\x07"));
}

fn write_now(text: &str) {
    use std::io::Write as _;
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}
