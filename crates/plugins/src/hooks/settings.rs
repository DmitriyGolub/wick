//! Hook settings in the Claude Code shape: `hooks.<Event> = [{ matcher, hooks = [command] }]`.

use std::collections::BTreeMap;
use std::path::Path;

use regex::Regex;
use serde::Deserialize;
use serde_json::Value;

/// Hooks per event name, as in the `hooks` key of a Claude Code `settings.json`.
pub type HookSettings = BTreeMap<String, Vec<MatcherGroup>>;

/// The events wick runs hooks for. Hooks of other events are kept but never run.
pub const EVENTS: [&str; 6] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "Stop",
];

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct MatcherGroup {
    pub matcher: String,
    pub hooks: Vec<HookCommand>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HookCommand {
    #[serde(rename = "type", default = "command_type")]
    pub kind: String,
    #[serde(default)]
    pub command: String,
    /// Seconds; 600 when unset, as in Claude Code.
    #[serde(default)]
    pub timeout: Option<u64>,
    #[serde(default, rename = "onFailure", alias = "on_failure")]
    pub on_failure: Option<OnFailure>,
}

/// What a hook that crashed, failed to start or timed out means.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnFailure {
    Continue,
    Block,
}

fn command_type() -> String {
    "command".into()
}

/// A matcher as Claude Code reads it: empty or `*` matches everything, plain names separated by
/// `|` or `,` match exactly, anything else is an unanchored regular expression.
#[derive(Debug, Clone)]
pub enum Matcher {
    All,
    Names(Vec<String>),
    Pattern(Regex),
}

impl Matcher {
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.is_empty() || text == "*" {
            return Ok(Self::All);
        }
        let plain = text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_- ,|".contains(character));
        if plain {
            let names = text
                .split(['|', ','])
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
                .collect();
            return Ok(Self::Names(names));
        }
        Regex::new(text)
            .map(Self::Pattern)
            .map_err(|error| format!("hook matcher '{text}' is not a valid pattern: {error}"))
    }

    /// True when any of the names matches; a tool goes by its Claude Code and its wick name.
    pub fn matches(&self, names: &[&str]) -> bool {
        match self {
            Self::All => true,
            Self::Names(wanted) => names
                .iter()
                .any(|name| wanted.iter().any(|wanted_name| wanted_name == name)),
            Self::Pattern(pattern) => names.iter().any(|name| pattern.is_match(name)),
        }
    }
}

/// Reads the `hooks` key of a Claude Code or Codex settings file. A missing file has no hooks.
pub fn read_file(path: &Path) -> Result<HookSettings, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(HookSettings::new());
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let mut value: Value =
        serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))?;
    match value.get_mut("hooks").map(Value::take) {
        None | Some(Value::Null) => Ok(HookSettings::new()),
        Some(hooks) => serde_json::from_value(hooks)
            .map_err(|error| format!("{}: hooks: {error}", path.display())),
    }
}
