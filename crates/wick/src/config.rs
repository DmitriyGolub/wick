use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use wick_tools::{Sandbox, SandboxMode};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub model: Option<String>,
    pub providers: BTreeMap<String, ProviderConfig>,
    pub permissions: PermissionConfig,
    pub limits: LimitConfig,
    pub sandbox: SandboxConfig,
}

impl Config {
    pub fn sandbox(&self) -> Result<Sandbox, String> {
        let mode = SandboxMode::parse(&self.sandbox.mode).ok_or_else(|| {
            format!(
                "unknown sandbox mode '{}'; use workspace-write, read-only or off",
                self.sandbox.mode
            )
        })?;
        Ok(Sandbox {
            mode,
            network: self.sandbox.network,
        })
    }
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

/// `mode` takes Codex names: `workspace-write`, `read-only`, and `off` or `danger-full-access`.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct SandboxConfig {
    pub mode: String,
    pub network: bool,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            mode: "workspace-write".into(),
            network: false,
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
        assert_eq!(config.sandbox().unwrap(), Sandbox::default());
    }

    #[test]
    fn reads_the_sandbox_and_refuses_unknown_modes() {
        let config: Config =
            toml::from_str("[sandbox]\nmode = \"danger-full-access\"\nnetwork = true\n").unwrap();
        assert_eq!(
            config.sandbox().unwrap(),
            Sandbox {
                mode: SandboxMode::Off,
                network: true
            }
        );
        let broken: Config = toml::from_str("[sandbox]\nmode = \"loose\"\n").unwrap();
        assert!(broken.sandbox().unwrap_err().contains("loose"));
    }
}
