//! API keys saved with `wick login PROVIDER`, in one JSON file only the user can read, as Codex
//! (`~/.codex/auth.json`) and opencode (`auth.json`) keep them. A key in the environment wins.

use std::collections::BTreeMap;
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, read};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode};

use crate::paths::Paths;

fn file() -> PathBuf {
    Paths::detect().config.join("auth.json")
}

fn load() -> BTreeMap<String, String> {
    std::fs::read_to_string(file())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// The saved key of `provider`, if there is one.
pub fn key(provider: &str) -> Option<String> {
    load().remove(provider).filter(|key| !key.is_empty())
}

/// Saves one value next to the keys, such as the Telegram chat paired with `/remote`.
pub fn save(name: &str, value: &str) -> Result<(), String> {
    let mut keys = load();
    keys.insert(name.to_owned(), value.to_owned());
    store(&keys)
}

/// Forgets one saved value, such as the paired Telegram chat.
pub fn forget(name: &str) -> Result<(), String> {
    let mut keys = load();
    if keys.remove(name).is_none() {
        return Ok(());
    }
    store(&keys)
}

/// The Telegram bot token, and the chat paired with it, as saved by `wick login telegram`.
pub const TELEGRAM: &str = "telegram";
pub const TELEGRAM_CHAT: &str = "telegram-chat";

fn store(keys: &BTreeMap<String, String>) -> Result<(), String> {
    let path = file();
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    let text = serde_json::to_string_pretty(keys).map_err(|error| error.to_string())?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut output = options
        .open(&path)
        .map_err(|error| format!("{}: {error}", path.display()))?;
    output
        .write_all(text.as_bytes())
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// `wick login PROVIDER`: reads the key without showing it and saves it.
pub fn login(provider: &str) -> ExitCode {
    if provider == TELEGRAM {
        eprint!("bot token from @BotFather in Telegram (not shown): ");
    } else {
        eprint!("API key for {provider} (not shown): ");
    }
    let _ = std::io::stderr().flush();
    let key = if std::io::stdin().is_terminal() {
        read_hidden()
    } else {
        let mut line = String::new();
        std::io::stdin()
            .lock()
            .read_line(&mut line)
            .ok()
            .map(|_| line)
    };
    eprintln!();
    let Some(key) = key
        .map(|key| key.trim().to_owned())
        .filter(|key| !key.is_empty())
    else {
        eprintln!("wick: no key given; nothing saved");
        return ExitCode::from(2);
    };
    let mut keys = load();
    keys.insert(provider.to_owned(), key);
    if provider == TELEGRAM {
        keys.remove(TELEGRAM_CHAT);
    }
    match store(&keys) {
        Ok(()) if provider == TELEGRAM => {
            eprintln!("saved; /remote in wick pairs your phone with the bot");
            ExitCode::SUCCESS
        }
        Ok(()) if wick_tools::Backend::parse(provider).is_some() => {
            eprintln!("saved; web_search can use it: search = \"{provider}\" under [web] picks it");
            ExitCode::SUCCESS
        }
        Ok(()) => {
            eprintln!("saved; try wick -m {provider}/MODEL or /model in wick");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("wick: cannot save the key: {error}");
            ExitCode::from(1)
        }
    }
}

/// `wick logout PROVIDER`: forgets the saved key.
pub fn logout(provider: &str) -> ExitCode {
    match forget_key(provider) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => {
            eprintln!("no saved key for {provider}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("wick: {error}");
            ExitCode::from(1)
        }
    }
}

/// Forgets the saved key of `provider`; false when there was none.
pub fn forget_key(provider: &str) -> Result<bool, String> {
    let mut keys = load();
    if provider == TELEGRAM {
        keys.remove(TELEGRAM_CHAT);
    }
    if keys.remove(provider).is_none() {
        return Ok(false);
    }
    store(&keys).map(|()| true)
}

/// The names that have a saved key, for `/logout`.
pub fn saved_names() -> Vec<String> {
    load()
        .into_iter()
        .filter(|(name, key)| name != TELEGRAM_CHAT && !key.is_empty())
        .map(|(name, _)| name)
        .collect()
}

fn read_hidden() -> Option<String> {
    enable_raw_mode().ok()?;
    let mut key = String::new();
    let finished = loop {
        let Ok(Event::Key(press)) = read() else {
            continue;
        };
        if press.kind == KeyEventKind::Release {
            continue;
        }
        match press.code {
            KeyCode::Enter => break true,
            KeyCode::Esc => break false,
            KeyCode::Char('c') if press.modifiers.contains(KeyModifiers::CONTROL) => break false,
            KeyCode::Backspace => {
                key.pop();
            }
            KeyCode::Char(character) => key.push(character),
            _ => {}
        }
    };
    let _ = disable_raw_mode();
    finished.then_some(key)
}
