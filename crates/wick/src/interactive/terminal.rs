//! Terminal modes the interface turns on and off: raw input, bracketed paste, focus reports and,
//! where the terminal has it, the kitty keyboard protocol, which tells Shift+Enter from Enter.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::Duration;

use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, EnableBracketedPaste, EnableFocusChange,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::execute;
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};

/// The xterm title stack: push the title the shell had, then pop it back after an empty title,
/// so terminals without the stack drop wick's title too.
const SAVE_TITLE: &str = "\x1b[22;0t";
const RESTORE_TITLE: &str = "\x1b]2;\x07\x1b[23;0t";

static ENHANCED: AtomicBool = AtomicBool::new(false);

/// What `[interface] notify` takes: `auto` is OSC 9 where the terminal shows it, else a bell.
pub const NOTIFY_NAMES: [&str; 5] = ["auto", "osc9", "osc777", "bel", "off"];
static NOTIFY: AtomicU8 = AtomicU8::new(0);
/// Whether the window has focus, as the terminal last reported: 0 unknown, 1 yes, 2 no.
static FOCUS: AtomicU8 = AtomicU8::new(0);
const FOCUSED: u8 = 1;
const AWAY: u8 = 2;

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
    let _ = execute!(std::io::stdout(), EnableBracketedPaste, EnableFocusChange);
    write_now(SAVE_TITLE);
    ENHANCED.store(true, Ordering::Relaxed);
    resume_keyboard();
    true
}

pub fn leave() {
    pause_keyboard();
    write_now(RESTORE_TITLE);
    let _ = execute!(std::io::stdout(), DisableBracketedPaste, DisableFocusChange);
    let _ = disable_raw_mode();
}

/// Ctrl+Z: gives the terminal back to the shell, stops the process with SIGTSTP and takes the
/// terminal again when the shell continues it.
#[cfg(unix)]
pub fn suspend() {
    leave();
    let _ = signal_hook::low_level::raise(signal_hook::consts::SIGTSTP);
    let _ = enable_raw_mode();
    let _ = execute!(std::io::stdout(), EnableBracketedPaste, EnableFocusChange);
    write_now(SAVE_TITLE);
    resume_keyboard();
}

#[cfg(not(unix))]
pub fn suspend() {}

/// SIGTERM and SIGHUP call `on_signal`, which ends the interface the usual way; if it has not
/// finished after a grace period, the commands wick started are stopped, the terminal is
/// restored here and the process exits.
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
            wick_tools::stop_all();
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

/// How to call for attention from now on; an unknown name keeps `auto`.
pub fn use_notify(name: Option<&str>) {
    let index = name
        .and_then(|name| NOTIFY_NAMES.iter().position(|known| *known == name))
        .and_then(|index| u8::try_from(index).ok())
        .unwrap_or(0);
    NOTIFY.store(index, Ordering::Relaxed);
}

/// The terminal said the window gained or lost focus.
pub fn focus_changed(focused: bool) {
    FOCUS.store(if focused { FOCUSED } else { AWAY }, Ordering::Relaxed);
}

/// A desktop notification as `[interface] notify` says, skipped while the window has focus:
/// OSC 9 (`iTerm2`, Ghostty, `WezTerm`, kitty, Windows Terminal), OSC 777 (foot, Konsole,
/// urxvt) or a bell, which most terminals turn into a mark or a sound.
pub fn notify(text: &str) {
    if FOCUS.load(Ordering::Relaxed) == FOCUSED {
        return;
    }
    let mode = NOTIFY_NAMES
        .get(usize::from(NOTIFY.load(Ordering::Relaxed)))
        .copied()
        .unwrap_or("auto");
    if let Some(sequence) = notification(mode, text, shows_notifications()) {
        write_now(&sequence);
    }
}

fn notification(mode: &str, text: &str, shows_osc9: bool) -> Option<String> {
    let text: String = text
        .chars()
        .filter(|character| !character.is_control())
        .collect();
    match mode {
        "off" => None,
        "osc9" => Some(format!("\x1b]9;{text}\x07")),
        "osc777" => Some(format!(
            "\x1b]777;notify;wick;{}\x07",
            text.replace(';', ",")
        )),
        "auto" if shows_osc9 => Some(format!("\x1b]9;{text}\x07")),
        _ => Some("\x07".to_owned()),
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

pub fn write_now(text: &str) {
    use std::io::Write as _;
    let mut stdout = std::io::stdout();
    let _ = stdout.write_all(text.as_bytes());
    let _ = stdout.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_notify_setting_writes_its_own_sequence() {
        assert_eq!(notification("off", "done", true), None);
        assert_eq!(notification("bel", "done", true).as_deref(), Some("\x07"));
        assert_eq!(
            notification("auto", "done\n", true).as_deref(),
            Some("\x1b]9;done\x07")
        );
        assert_eq!(notification("auto", "done", false).as_deref(), Some("\x07"));
        assert_eq!(
            notification("osc777", "a; b", false).as_deref(),
            Some("\x1b]777;notify;wick;a, b\x07")
        );
    }
}
