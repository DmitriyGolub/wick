use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub model: Option<String>,
    pub providers: BTreeMap<String, ProviderConfig>,
    pub permissions: PermissionConfig,
    pub limits: LimitConfig,
    pub mcp: McpConfig,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    pub servers: BTreeMap<String, McpServerConfig>,
    /// Project folders whose `.mcp.json` wick may start. The list lives in the user config, so
    /// a cloned repository cannot trust itself.
    pub trusted_projects: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct McpServerConfig {
    pub command: String,
    #[serde(rename = "args")]
    pub arguments: Vec<String>,
    #[serde(rename = "env")]
    pub environment: BTreeMap<String, String>,
    pub startup_timeout_secs: u64,
    pub timeout_secs: u64,
}

impl Default for McpServerConfig {
    fn default() -> Self {
        Self {
            command: String::new(),
            arguments: Vec::new(),
            environment: BTreeMap::new(),
            startup_timeout_secs: 30,
            timeout_secs: 600,
        }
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
    }

    #[test]
    fn reads_mcp_servers_with_args_and_env() {
        let config: Config = toml::from_str(
            "[mcp.servers.docs]\ncommand = \"npx\"\nargs = [\"-y\", \"docs-mcp\"]\nenv = { TOKEN = \"t\" }\n",
        )
        .unwrap();
        let docs = &config.mcp.servers["docs"];
        assert_eq!(docs.command, "npx");
        assert_eq!(docs.arguments, ["-y", "docs-mcp"]);
        assert_eq!(docs.environment["TOKEN"], "t");
        assert_eq!(docs.startup_timeout_secs, 30);
    }
}
