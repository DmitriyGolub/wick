use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use wick_plugins::hooks::settings::HookSettings;
use wick_tools::{Backend, Sandbox, SandboxMode, SearchSettings, WebSettings};

mod media;

pub use media::{ImageConfig, MediaChoice, MediaConfig, MediaOptions};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Config {
    /// `model = "provider/model"`, or a `[model]` table with `name` and `effort`.
    pub model: Option<ModelSetting>,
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
    pub sandbox: SandboxConfig,
    pub mcp: McpConfig,
    /// The older form of `[media] image`, still read when `[media] image` is unset.
    pub images: ImageConfig,
    pub media: MediaConfig,
    pub remote: RemoteConfig,
    /// Dollars per million tokens by `provider/model`, over the built-in table:
    /// `[prices."openai/gpt-5.5"]` with `input`, `output`, `cached_input` and `cache_write`.
    pub prices: BTreeMap<String, crate::pricing::Price>,
    pub web: WebConfig,
    pub trust: TrustConfig,
    pub rules: RulesConfig,
    /// Settings for one model, by `provider/model` or the bare model name:
    /// `[models."lmstudio/qwen/qwen3.5-9b"]` with `context`, the context size in tokens, over
    /// what the server says.
    pub models: BTreeMap<String, ModelConfig>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ModelConfig {
    pub context: Option<u64>,
}

/// `[remote]`: the Telegram bot behind `/remote`.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RemoteConfig {
    /// Sends tool output to the chat too, not only one line per call.
    pub full_output: bool,
    /// The Bot API server, for a self-hosted `telegram-bot-api`.
    pub api_url: String,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            full_output: false,
            api_url: crate::remote::API.to_owned(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum ModelSetting {
    Name(String),
    Table(ModelTable),
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ModelTable {
    pub name: Option<String>,
    /// `off`, `low`, `medium` or `high`; unset leaves the provider's default.
    pub effort: Option<String>,
}

impl Config {
    pub fn model_name(&self) -> Option<&str> {
        match self.model.as_ref()? {
            ModelSetting::Name(name) => Some(name),
            ModelSetting::Table(table) => table.name.as_deref(),
        }
    }

    /// The configured effort; an unknown word is an error that names it.
    pub fn effort(&self) -> Result<Option<wick_wire::Effort>, String> {
        let Some(ModelSetting::Table(ModelTable {
            effort: Some(name), ..
        })) = &self.model
        else {
            return Ok(None);
        };
        wick_wire::Effort::parse(name).map(Some).ok_or_else(|| {
            format!("unknown effort '{name}' in [model]; use off, low, medium or high")
        })
    }

    /// `[models."provider/model"] context`, or the entry under the bare model name.
    pub fn model_context(&self, provider: &str, model: &str) -> Option<u64> {
        self.models
            .get(&format!("{provider}/{model}"))
            .or_else(|| self.models.get(model))
            .and_then(|settings| settings.context)
    }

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

/// `[rules]`: `home = false` leaves out the rule files in the home folder.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct RulesConfig {
    /// Reads `AGENTS.md` in the config folder, `~/.codex/AGENTS.md` and `~/.claude/CLAUDE.md`
    /// before the project's rules.
    pub home: bool,
}

impl Default for RulesConfig {
    fn default() -> Self {
        Self { home: true }
    }
}

/// Project folders whose own skills, commands and `.mcp.json` wick may load. The list lives in
/// the user config, so a cloned repository cannot trust itself.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct TrustConfig {
    pub projects: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct McpConfig {
    pub servers: BTreeMap<String, McpServerConfig>,
    /// The older name of `[trust] projects`; both lists are read.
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
    /// Send `cache_control` breakpoints; unset, they go to Claude models only.
    pub cache_control: Option<bool>,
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
    /// The context in tokens for every model whose server does not report it; a model's own
    /// `[models."provider/model"] context` comes first.
    pub context_window: Option<u64>,
    /// Share of the context after which wick frees room by itself; unset, it keeps 15% of the
    /// window and at least 16 000 tokens free.
    pub compact_at: Option<f64>,
    /// Sessions older than this many days are removed; 0 keeps them all.
    pub keep_sessions_days: u32,
    /// Model requests at once, subagents included. Unset: the slots a local server reports, one
    /// when it does not say, and no limit for a cloud provider.
    pub parallel_requests: Option<usize>,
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
            parallel_requests: None,
        }
    }
}

/// `mode` takes Codex names: `workspace-write`, `read-only`, and `off` or `danger-full-access`.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct SandboxConfig {
    pub mode: String,
    /// Off by default. Loopback stays open either way, so a dev server can listen and tests
    /// can reach it; on macOS that includes servers already running on this machine, on Linux
    /// only those the same command started. `true` opens the whole network.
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

/// `[web]`: `web_fetch` is on unless `fetch = false`; `web_search` needs a backend.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct WebConfig {
    pub fetch: bool,
    /// `brave`, `tavily`, `exa`, `parallel`, `jina` or `searxng`; `""` turns search off. Unset,
    /// the first of them with a key in the environment or saved with `wick login`.
    pub search: Option<String>,
    /// The `SearXNG` instance, or another address for the chosen API.
    pub url: Option<String>,
    /// Lets `web_fetch` reach localhost and private networks.
    pub allow_private: bool,
}

impl Default for WebConfig {
    fn default() -> Self {
        Self {
            fetch: true,
            search: None,
            url: None,
            allow_private: false,
        }
    }
}

impl Config {
    /// The web settings, with the key of the search backend found by `key`.
    pub fn web(&self, key: impl Fn(Backend) -> Option<String>) -> Result<WebSettings, String> {
        let web = &self.web;
        let backend = match web.search.as_deref().map(str::trim) {
            Some("") => None,
            Some(name) => Some(Backend::parse(name).ok_or_else(|| {
                format!("unknown search '{name}' under [web]; use brave, tavily, exa, parallel, jina or searxng")
            })?),
            None => Backend::ALL
                .into_iter()
                .find(|backend| backend.key_variable().is_some() && key(*backend).is_some()),
        };
        if backend == Some(Backend::Searxng) && web.url.is_none() {
            return Err(
                "search = \"searxng\" needs url under [web], such as http://localhost:8888".into(),
            );
        }
        Ok(WebSettings {
            fetch: web.fetch,
            allow_private: web.allow_private,
            search: backend.map(|backend| SearchSettings {
                backend,
                key: key(backend),
                url: web.url.clone(),
            }),
        })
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

/// The user config for work that started after `prepare` already refused a broken file.
pub fn load_or_default() -> Config {
    load(&crate::paths::Paths::detect().config_file()).unwrap_or_default()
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
                if path.has_root() {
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
        assert_eq!(config.model_name(), Some("local/qwen"));
        assert_eq!(config.permissions.mode, "ask");
        assert_eq!(config.limits.stream_idle_secs, 120);
        assert_eq!(config.sandbox().unwrap(), Sandbox::default());
    }

    #[test]
    fn reads_the_context_of_one_model() {
        let config: Config =
            toml::from_str("[models.\"lmstudio/qwen/qwen3.5-9b\"]\ncontext = 32768\n").unwrap();
        assert_eq!(
            config.model_context("lmstudio", "qwen/qwen3.5-9b"),
            Some(32_768)
        );
        assert_eq!(config.model_context("ollama", "qwen/qwen3.5-9b"), None);
    }

    #[test]
    fn reads_the_model_as_a_name_or_a_table_with_effort() {
        let table: Config =
            toml::from_str("[model]\nname = \"openrouter/x\"\neffort = \"high\"\n").unwrap();
        assert_eq!(table.model_name(), Some("openrouter/x"));
        assert_eq!(table.effort(), Ok(Some(wick_wire::Effort::High)));
        let broken: Config = toml::from_str("[model]\neffort = \"max\"\n").unwrap();
        assert!(broken.effort().unwrap_err().contains("max"));
        assert_eq!(Config::default().effort(), Ok(None));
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

    #[test]
    fn picks_the_search_backend_from_the_config_or_the_keys() {
        let none = Config::default().web(|_| None).unwrap();
        assert!(none.fetch && none.search.is_none());
        let found = Config::default()
            .web(|backend| (backend == Backend::Exa).then(|| "key".to_owned()))
            .unwrap();
        assert_eq!(found.search.unwrap().backend, Backend::Exa);
        let chosen: Config =
            toml::from_str("[web]\nsearch = \"searxng\"\nurl = \"http://localhost:8888\"\n")
                .unwrap();
        let settings = chosen.web(|_| None).unwrap().search.unwrap();
        assert_eq!(settings.url.as_deref(), Some("http://localhost:8888"));
        let off: Config = toml::from_str("[web]\nsearch = \"\"\nfetch = false\n").unwrap();
        let settings = off.web(|_| Some("key".into())).unwrap();
        assert!(!settings.fetch && settings.search.is_none());
        let unknown: Config = toml::from_str("[web]\nsearch = \"bing\"\n").unwrap();
        assert!(unknown.web(|_| None).unwrap_err().contains("bing"));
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
