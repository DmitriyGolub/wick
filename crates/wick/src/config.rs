use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use wick_plugins::hooks::settings::HookSettings;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub model: Option<String>,
    pub providers: BTreeMap<String, ProviderConfig>,
    pub permissions: PermissionConfig,
    pub limits: LimitConfig,
    /// Hook commands in the Claude Code format, so existing scripts run unchanged:
    /// `[[hooks.PreToolUse]]` with `matcher = "Bash"`, then `[[hooks.PreToolUse.hooks]]` with
    /// `command`, `timeout` (seconds) and `onFailure` (`continue` or `block`). wick runs
    /// `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `PostToolUseFailure` and
    /// `Stop`. Matchers see both names of a tool: `Bash` and `bash`, `Edit` and `edit`.
    pub hooks: HookSettings,
    /// JSON settings files whose `hooks` key runs too, such as `~/.claude/settings.json`.
    /// Absolute or `~/` paths only: hooks run any command, so wick never reads a project's own
    /// `.claude/settings.json` or `.codex/hooks.json`, and a relative path here would trust every
    /// project at once.
    pub hook_files: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProviderConfig {
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PermissionConfig {
    pub mode: String,
    pub allow: Vec<String>,
    pub ask: Vec<String>,
    pub deny: Vec<String>,
}

impl Default for PermissionConfig {
    fn default() -> Self {
        Self {
            mode: "ask".into(),
            allow: vec![],
            ask: vec![],
            deny: vec![],
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct LimitConfig {
    pub stream_idle_secs: u64,
    pub stream_idle_local_secs: u64,
    pub max_output_tokens: Option<u32>,
    /// The model's context in tokens, for servers that do not report it.
    pub context_window: Option<u64>,
    /// Share of the context after which wick frees room by itself; unset, it keeps 15% of the
    /// window and at least 16 000 tokens free.
    pub compact_at: Option<f64>,
    /// Sessions older than this many days are removed; 0 keeps them all.
    pub keep_sessions_days: u32,
}

impl Default for LimitConfig {
    fn default() -> Self {
        Self {
            stream_idle_secs: 120,
            stream_idle_local_secs: 600,
            max_output_tokens: None,
            context_window: None,
            compact_at: None,
            keep_sessions_days: 30,
        }
    }
}

/// Reads the user config. A missing file is an empty config; a broken one names the file.
pub fn load(path: &Path) -> Result<Config, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text).map_err(|error| format!("{}: {error}", path.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

impl Config {
    /// `hook_files` with `~/` expanded; a relative path is an error that names it.
    pub fn hook_paths(&self, home: &Path) -> Result<Vec<PathBuf>, String> {
        self.hook_files
            .iter()
            .map(|file| {
                let path = file
                    .strip_prefix("~/")
                    .map_or_else(|| PathBuf::from(file), |rest| home.join(rest));
                if path.is_absolute() {
                    Ok(path)
                } else {
                    Err(format!(
                        "hook_files: '{file}' must be an absolute path or start with ~/"
                    ))
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_providers_and_keeps_defaults() {
        let config: Config = toml::from_str(
            "model = \"local/qwen\"\n[providers.local]\nbase_url = \"http://127.0.0.1:8080/v1\"\n[permissions]\nallow = [\"bash(cargo test*)\"]\n",
        )
        .unwrap();
        assert_eq!(config.model.as_deref(), Some("local/qwen"));
        assert_eq!(config.permissions.mode, "ask");
        assert_eq!(config.limits.stream_idle_secs, 120);
    }

    #[test]
    fn reads_hooks_in_the_claude_code_shape() {
        let config: Config = toml::from_str(
            "hook_files = [\"~/.claude/settings.json\"]\n[[hooks.PreToolUse]]\nmatcher = \"Bash\"\n[[hooks.PreToolUse.hooks]]\ntype = \"command\"\ncommand = \"guard.sh\"\ntimeout = 5\n",
        )
        .unwrap();
        let group = &config.hooks["PreToolUse"][0];
        assert_eq!(group.matcher, "Bash");
        assert_eq!(group.hooks[0].command, "guard.sh");
        assert_eq!(group.hooks[0].timeout, Some(5));
        assert_eq!(
            config.hook_paths(Path::new("/home/me")).unwrap(),
            [PathBuf::from("/home/me/.claude/settings.json")]
        );
        let relative = Config {
            hook_files: vec![".claude/settings.json".into()],
            ..Config::default()
        };
        assert!(relative.hook_paths(Path::new("/home/me")).is_err());
    }
}
