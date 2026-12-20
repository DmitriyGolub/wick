use std::fmt::Write;
use std::time::Duration;

use wick_agent::ModelTarget;
use wick_wire::{Client, Endpoint, ReasoningField};

use crate::config::Config;

/// Built-in providers that speak Chat Completions. The config can add or override any of them.
const BUILT_IN: &[(&str, &str, Option<&str>)] = &[
    (
        "openrouter",
        "https://openrouter.ai/api/v1",
        Some("OPENROUTER_API_KEY"),
    ),
    (
        "openai",
        "https://api.openai.com/v1",
        Some("OPENAI_API_KEY"),
    ),
    (
        "groq",
        "https://api.groq.com/openai/v1",
        Some("GROQ_API_KEY"),
    ),
    (
        "deepseek",
        "https://api.deepseek.com/v1",
        Some("DEEPSEEK_API_KEY"),
    ),
    (
        "gemini",
        "https://generativelanguage.googleapis.com/v1beta/openai",
        Some("GEMINI_API_KEY"),
    ),
    ("ollama", "http://127.0.0.1:11434/v1", None),
    ("lmstudio", "http://127.0.0.1:1234/v1", None),
    ("llama", "http://127.0.0.1:8080/v1", None),
];

/// Turns `provider/model`, or nothing, into a target. With nothing set, looks for a local server.
pub fn resolve(
    wanted: Option<&str>,
    config: &Config,
    client: &Client,
) -> Result<ModelTarget, String> {
    let Some(wanted) = wanted.or(config.model_name()) else {
        return local_target(config, client);
    };
    let (provider, model) = wanted
        .split_once('/')
        .ok_or_else(|| format!("model '{wanted}' should look like provider/model, for example openrouter/qwen/qwen3-coder"))?;
    let (base_url, key_env) = provider_settings(provider, config)?;
    let api_key = api_key(provider, key_env.as_deref());
    if api_key.is_none()
        && let Some(name) = &key_env
    {
        return Err(format!(
            "no key for {provider}: run `wick login {provider}` or set {name}"
        ));
    }
    let local = is_local(&base_url);
    let mut target = target(base_url, api_key, model.to_owned(), local, config);
    provider.clone_into(&mut target.endpoint.provider);
    if provider == "openrouter" {
        target.reasoning_field = ReasoningField::OpenRouter;
    }
    target.cache_breakpoints = cache_breakpoints(provider, model, config);
    Ok(target)
}

/// Whether to mark cache breakpoints: the provider's `cache_control` setting, else on for Claude
/// models, which cache only where marked. `OpenAI`, `DeepSeek` and Gemini cache by themselves.
fn cache_breakpoints(provider: &str, model: &str, config: &Config) -> bool {
    let configured = config
        .providers
        .get(provider)
        .and_then(|custom| custom.cache_control);
    configured.unwrap_or_else(|| {
        let model = model.to_ascii_lowercase();
        model.starts_with("anthropic/") || model.contains("claude")
    })
}

fn provider_settings(provider: &str, config: &Config) -> Result<(String, Option<String>), String> {
    let built_in = BUILT_IN.iter().find(|(name, _, _)| *name == provider);
    let custom = config.providers.get(provider);
    let base_url = custom
        .and_then(|custom| custom.base_url.clone())
        .or_else(|| built_in.map(|(_, url, _)| (*url).to_owned()))
        .ok_or_else(|| {
            format!(
                "unknown provider '{provider}'; known: {}",
                known_providers(config)
            )
        })?;
    let key_env = custom
        .and_then(|custom| custom.api_key_env.clone())
        .or_else(|| built_in.and_then(|(_, _, key)| key.map(str::to_owned)));
    Ok((base_url, key_env))
}

/// The key from the environment variable, else the one saved with `wick login`.
pub fn api_key(provider: &str, key_env: Option<&str>) -> Option<String> {
    key_env
        .and_then(|name| std::env::var(name).ok())
        .filter(|key| !key.is_empty())
        .or_else(|| crate::auth::key(provider))
}

/// The environment variables that hold model keys, built-in and configured.
pub fn key_variables(config: &Config) -> Vec<String> {
    let mut names: Vec<String> = BUILT_IN
        .iter()
        .filter_map(|(_, _, key)| key.map(str::to_owned))
        .collect();
    names.extend(
        config
            .providers
            .values()
            .filter_map(|provider| provider.api_key_env.clone()),
    );
    names
}

/// The key for `provider` from its environment variable or `wick login`.
pub fn key_for(provider: &str, config: &Config) -> Option<String> {
    let (_, key_env) = provider_settings(provider, config).ok()?;
    api_key(provider, key_env.as_deref())
}

/// The environment variable that holds the key for `provider`, for hints.
pub fn key_variable(provider: &str, config: &Config) -> Option<String> {
    provider_settings(provider, config).ok()?.1
}

/// The model last chosen with `/model`, if one was saved.
pub fn remembered(paths: &crate::paths::Paths) -> Option<String> {
    let text = std::fs::read_to_string(paths.last_model()).ok()?;
    Some(text.trim().to_owned()).filter(|name| name.contains('/'))
}

/// Saves `provider/model` for the next start; a failure only loses the memory.
pub fn remember(paths: &crate::paths::Paths, name: &str) {
    let file = paths.last_model();
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    let _ = std::fs::write(file, format!("{name}\n"));
}

pub fn is_known(provider: &str, config: &Config) -> bool {
    config.providers.contains_key(provider) || BUILT_IN.iter().any(|(name, _, _)| *name == provider)
}

/// How many model requests may run at once: the config's cap, else a local server's slots, one
/// while it has not said, else no limit.
pub fn request_limit(cap: Option<usize>, base_url: &str, slots: Option<usize>) -> Option<usize> {
    cap.or_else(|| is_local(base_url).then(|| slots.unwrap_or(1)))
}

/// The model's context size: its own `[models]` entry, what the server said, the global
/// `limits.context_window`, and for a cloud model the usual size of its family. A local server
/// loads a model with a size of its own choosing, so the family size is no guide there.
pub fn context_window(config: &Config, target: &ModelTarget, reported: Option<u64>) -> Option<u64> {
    config
        .model_context(&target.endpoint.provider, &target.model)
        .or(reported)
        .or(config.limits.context_window)
        .or_else(|| {
            (!is_local(&target.endpoint.base_url))
                .then(|| wick_wire::windows::known_window(&target.model))
                .flatten()
        })
}

/// The port in `http://127.0.0.1:1234/v1`.
pub fn port(base_url: &str) -> &str {
    base_url
        .rsplit(':')
        .next()
        .unwrap_or_default()
        .trim_end_matches("/v1")
}

pub fn is_local(base_url: &str) -> bool {
    ["//127.0.0.1", "//localhost", "//[::1]"]
        .iter()
        .any(|host| base_url.contains(host))
}

/// Every provider wick can reach now: local servers and those with a key, with their URL and
/// key, for `/model` to list.
pub fn reachable(config: &Config) -> Vec<(String, String, Option<String>)> {
    let mut names: Vec<String> = BUILT_IN
        .iter()
        .map(|(name, _, _)| (*name).to_owned())
        .collect();
    names.extend(config.providers.keys().cloned());
    let mut seen = std::collections::BTreeSet::new();
    names.retain(|name| seen.insert(name.clone()));
    names
        .into_iter()
        .filter_map(|name| {
            let (base_url, key_env) = provider_settings(&name, config).ok()?;
            let key = api_key(&name, key_env.as_deref());
            (key.is_some() || is_local(&base_url)).then_some((name, base_url, key))
        })
        .collect()
}

fn local_target(config: &Config, client: &Client) -> Result<ModelTarget, String> {
    let server = client.find_local_server().ok_or_else(no_model_hint)?;
    let model = server.models.first().cloned().unwrap_or_default();
    let provider = BUILT_IN
        .iter()
        .find(|(_, base_url, _)| *base_url == server.base_url)
        .map_or("local", |(name, _, _)| *name);
    let mut found = target(server.base_url, None, model, true, config);
    provider.clone_into(&mut found.endpoint.provider);
    Ok(found)
}

fn target(
    base_url: String,
    api_key: Option<String>,
    model: String,
    local: bool,
    config: &Config,
) -> ModelTarget {
    let reasoning_field = if local {
        ReasoningField::LocalTemplate
    } else {
        ReasoningField::ReasoningEffort
    };
    let idle = if local {
        config.limits.stream_idle_local_secs
    } else {
        config.limits.stream_idle_secs
    };
    ModelTarget {
        endpoint: Endpoint {
            provider: "local".into(),
            base_url,
            api_key,
            idle_timeout: Duration::from_secs(idle),
        },
        model,
        max_tokens: config.limits.max_output_tokens,
        cache_breakpoints: false,
        effort: config.effort().ok().flatten(),
        reasoning_field,
    }
}

fn known_providers(config: &Config) -> String {
    let mut names: Vec<&str> = BUILT_IN.iter().map(|(name, _, _)| *name).collect();
    names.extend(config.providers.keys().map(String::as_str));
    names.join(", ")
}

fn no_model_hint() -> String {
    let keys: Vec<&str> = BUILT_IN
        .iter()
        .filter_map(|(name, _, key)| {
            key.filter(|key| std::env::var_os(key).is_some() || crate::auth::key(name).is_some())
                .map(|_| *name)
        })
        .collect();
    let mut hint = String::from(
        "no model chosen and no local server found on ports 11434, 1234, 9931, 8080, 8000.\n",
    );
    if keys.is_empty() {
        hint.push_str("Start Ollama, LM Studio or llama-server, or set an API key such as OPENROUTER_API_KEY.");
    } else {
        let _ = write!(
            hint,
            "Keys found for: {}. Pick a model with -m {}/<model>.",
            keys.join(", "),
            keys[0]
        );
    }
    hint
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_models_own_context_wins_and_a_family_size_is_the_last_guess() {
        let config: Config = toml::from_str(
            "[models.\"openrouter/qwen/qwen3-coder\"]\ncontext = 65536\n[models.\"gemma\"]\ncontext = 8192\n",
        )
        .unwrap_or_default();
        let cloud = |model: &str| {
            let mut target = target(
                "https://openrouter.ai/api/v1".into(),
                None,
                model.into(),
                false,
                &config,
            );
            "openrouter".clone_into(&mut target.endpoint.provider);
            target
        };
        assert_eq!(
            context_window(&config, &cloud("qwen/qwen3-coder"), Some(262_144)),
            Some(65_536)
        );
        assert_eq!(context_window(&config, &cloud("gemma"), None), Some(8_192));
        assert_eq!(
            context_window(
                &config,
                &cloud("anthropic/claude-opus-4.5"),
                Some(1_000_000)
            ),
            Some(1_000_000)
        );
        assert_eq!(
            context_window(&config, &cloud("anthropic/claude-opus-4.5"), None),
            Some(200_000)
        );
        let local = target(
            "http://127.0.0.1:1234/v1".into(),
            None,
            "qwen/qwen3.5-9b".into(),
            true,
            &config,
        );
        assert_eq!(context_window(&config, &local, None), None);
    }

    #[test]
    fn local_servers_get_their_slots_and_the_cloud_no_limit() {
        let local = "http://127.0.0.1:8080/v1";
        assert_eq!(request_limit(None, local, None), Some(1));
        assert_eq!(request_limit(None, local, Some(4)), Some(4));
        assert_eq!(
            request_limit(None, "https://api.example.com/v1", Some(4)),
            None
        );
        assert_eq!(
            request_limit(Some(2), "https://api.example.com/v1", None),
            Some(2)
        );
    }

    #[test]
    fn remembers_the_chosen_model() {
        let folder = tempfile::tempdir().unwrap();
        let paths = crate::paths::Paths {
            config: folder.path().join("config"),
            state: folder.path().join("state"),
        };
        assert_eq!(remembered(&paths), None);
        remember(&paths, "openrouter/qwen/qwen3-coder");
        assert_eq!(
            remembered(&paths).as_deref(),
            Some("openrouter/qwen/qwen3-coder")
        );
    }

    #[test]
    fn config_overrides_built_in_provider_url() {
        let config: Config =
            toml::from_str("[providers.ollama]\nbase_url = \"http://box:11434/v1\"\n").unwrap();
        let target = resolve(Some("ollama/qwen3-coder"), &config, &Client::new()).unwrap();
        assert_eq!(target.endpoint.base_url, "http://box:11434/v1");
        assert_eq!(target.model, "qwen3-coder");
        assert!(
            resolve(Some("nowhere/x"), &config, &Client::new())
                .unwrap_err()
                .contains("unknown provider")
        );
    }

    #[test]
    fn marks_cache_breakpoints_for_claude_models_unless_the_config_says_no() {
        let config: Config = toml::from_str(
            "[providers.hub]\nbase_url = \"http://127.0.0.1:9/v1\"\n[providers.plain]\nbase_url = \"http://127.0.0.1:9/v1\"\ncache_control = false\n",
        )
        .unwrap();
        let client = Client::new();
        let cached = |wanted: &str| {
            resolve(Some(wanted), &config, &client)
                .unwrap()
                .cache_breakpoints
        };
        assert!(cached("hub/claude-opus-5-5"));
        assert!(!cached("hub/deepseek-v4"));
        assert!(!cached("plain/claude-opus-5-5"));
        assert!(cached("ollama/anthropic/claude"));
    }

    #[test]
    fn each_provider_reads_the_effort_where_it_expects_it() {
        let config: Config = toml::from_str(
            "[model]\neffort = \"low\"\n[providers.hub]\nbase_url = \"https://hub.example/v1\"\n",
        )
        .unwrap();
        let field = |wanted: &str| {
            let target = resolve(Some(wanted), &config, &Client::new()).unwrap();
            assert_eq!(target.effort, Some(wick_wire::Effort::Low));
            target.reasoning_field
        };
        assert_eq!(field("ollama/qwen3"), ReasoningField::LocalTemplate);
        assert_eq!(field("lmstudio/qwen3"), ReasoningField::LocalTemplate);
        assert_eq!(
            field("hub/claude-opus-5-5"),
            ReasoningField::ReasoningEffort
        );
    }
}
