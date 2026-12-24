use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use wick_plugins::hooks::settings::HookSettings;
use wick_tools::{Backend, SearchSettings, WebSettings};

pub mod edit;
pub mod grants;
mod lists;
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
    pub hooks: HooksConfig,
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
    /// `[statusline] command = "~/.config/wick/statusline.sh"`: a command whose output replaces
    /// the footer. It reads Claude Code's status line JSON on stdin; `"off"` keeps the footer.
    pub statusline: StatusLineConfig,
    pub interface: InterfaceConfig,
    /// `[projects."/path/to/repo".permissions] allow = [...]`: rules saved with "always in this
    /// project". They live in the user config, so a repository cannot grant itself anything.
    pub projects: BTreeMap<String, ProjectConfig>,
    pub tools: ToolsConfig,
    pub browser: crate::browser::BrowserConfig,
}

/// `[hooks]`: hook commands by event, and `pass_keys = true` to let them see the model keys,
/// which wick takes out of their environment otherwise.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HooksConfig {
    pub pass_keys: bool,
    #[serde(flatten)]
    pub events: HookSettings,
}

/// `[tools]`: `plan = false` leaves out the `plan` tool, for the smallest models.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ToolsConfig {
    pub plan: bool,
    /// Leaves out the `agent` and `browser` tools, which a small model rarely uses well and
    /// whose descriptions it reads with every request. Unset, on for a model on a local server.
    pub small: Option<bool>,
    /// Seconds a `bash` call waits before a command that still runs goes on as a job.
    pub bash_yield_secs: u64,
}

impl Default for ToolsConfig {
    fn default() -> Self {
        Self {
            plan: true,
            small: None,
            bash_yield_secs: 120,
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProjectConfig {
    pub permissions: ProjectPermissions,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ProjectPermissions {
    pub allow: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct StatusLineConfig {
    pub command: Option<String>,
    /// What wick's own footer shows, in order: `model`, `context`, `tokens`, `cache`, `cost`,
    /// `time`, `mode`, `branch` and `cwd`.
    pub items: Option<Vec<String>>,
}

/// `[interface]`: how the interface looks and when it calls for attention.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct InterfaceConfig {
    /// `auto`, `dark`, `light`, `ansi`, `dark-colorblind` or `light-colorblind`.
    pub theme: Option<String>,
    /// `auto`, `osc9`, `osc777`, `bel` or `off`.
    pub notify: Option<String>,
    /// `"line"` leaves one line where the model thought, `"full"` the whole thought.
    pub thinking: Option<String>,
}

impl InterfaceConfig {
    pub fn full_thinking(&self) -> bool {
        self.thinking.as_deref() == Some("full")
    }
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
    /// Commands that only read, after the built-in ones: `"mytool status"` covers
    /// `mytool status --all`. `read_only_replace = true` drops the built-in ones.
    pub read_only: Vec<String>,
    pub read_only_replace: bool,
}

impl Default for PermissionConfig {
    fn default() -> Self {
        Self {
            mode: "ask".into(),
            allow: vec![],
            ask: vec![],
            deny: vec![],
            read_only: vec![],
            read_only_replace: false,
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
    /// A turn stops once it made this many model requests.
    pub turn_requests: Option<u64>,
    /// A turn stops once it cost this many dollars, when the price is known.
    pub turn_dollars: Option<f64>,
    /// Loop detection, 0 turns a check off: the same call with the same arguments and result
    /// this many times,
    pub loop_repeated_calls: usize,
    /// this many steps in a row that change no file and bring no new output,
    pub loop_idle_steps: usize,
    /// or one line of a reply said this many times. The model is warned once, then the turn ends.
    pub loop_repeated_lines: usize,
}

impl LimitConfig {
    pub fn loops(&self) -> wick_agent::LoopLimits {
        wick_agent::LoopLimits {
            repeated_calls: self.loop_repeated_calls,
            idle_steps: self.loop_idle_steps,
            repeated_lines: self.loop_repeated_lines,
        }
    }
}

impl Default for LimitConfig {
    fn default() -> Self {
        let loops = wick_agent::LoopLimits::default();
        Self {
            stream_idle_secs: 120,
            stream_idle_local_secs: 600,
            max_output_tokens: None,
            context_window: None,
            compact_at: None,
            keep_sessions_days: 30,
            parallel_requests: None,
            turn_requests: None,
            turn_dollars: None,
            loop_repeated_calls: loops.repeated_calls,
            loop_idle_steps: loops.idle_steps,
            loop_repeated_lines: loops.repeated_lines,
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
    /// Commands that get the network inside the sandbox, after the built-in ones such as
    /// `git fetch`; `network_commands_replace = true` drops those.
    pub network_commands: Vec<String>,
    pub network_commands_replace: bool,
    /// Programs that run outside the sandbox from the start, matched anywhere in the command,
    /// after the built-in browsers and app bundles on macOS; `outside_sandbox_replace = true`
    /// drops those.
    pub outside_sandbox: Vec<String>,
    pub outside_sandbox_replace: bool,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        Self {
            mode: "workspace-write".into(),
            network: false,
            network_commands: Vec::new(),
            network_commands_replace: false,
            outside_sandbox: Vec::new(),
            outside_sandbox_replace: false,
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
    /// The rules saved for the project folder `project`, a canonical path.
    pub fn project_grants(&self, project: &Path) -> Vec<String> {
        self.projects
            .iter()
            .filter(|(folder, _)| {
                let folder = crate::trust::home_expanded(folder);
                folder == project || folder.canonicalize().is_ok_and(|folder| folder == project)
            })
            .flat_map(|(_, settings)| settings.permissions.allow.iter().cloned())
            .collect()
    }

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
mod tests;
