use super::*;
use wick_tools::SandboxMode;

#[test]
fn reads_providers_and_keeps_defaults() {
    let config: Config = toml::from_str(
        "model = \"local/qwen\"\n[providers.local]\nbase_url = \"http://127.0.0.1:8080/v1\"\n[permissions]\nallow = [\"bash(cargo test*)\"]\n",
    )
    .unwrap();
    assert_eq!(config.model_name(), Some("local/qwen"));
    assert_eq!(config.permissions.mode, "ask");
    assert_eq!(config.limits.stream_idle_secs, 120);
    let sandbox = config.sandbox().unwrap();
    assert_eq!(sandbox.mode, SandboxMode::WorkspaceWrite);
    assert!(!sandbox.network && sandbox.network_commands.contains(&"gh".to_owned()));
    assert!(config.tools.plan);
    let without: Config = toml::from_str("[tools]\nplan = false\n").unwrap();
    assert!(!without.tools.plan);
    assert_eq!(without.tools.bash_yield_secs, 120);
    let patient: Config = toml::from_str("[tools]\nbash_yield_secs = 3600\n").unwrap();
    assert_eq!(patient.tools.bash_yield_secs, 3600);
    assert_eq!(patient.tools.small, None);
    let full: Config = toml::from_str("[tools]\nsmall = false\n").unwrap();
    assert_eq!(full.tools.small, Some(false));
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
    let sandbox = config.sandbox().unwrap();
    assert_eq!((sandbox.mode, sandbox.network), (SandboxMode::Off, true));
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
        toml::from_str("[web]\nsearch = \"searxng\"\nurl = \"http://localhost:8888\"\n").unwrap();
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
    let group = &config.hooks.events["PreToolUse"][0];
    assert!(!config.hooks.pass_keys);
    let passing: Config = toml::from_str("[hooks]\npass_keys = true\n").unwrap();
    assert!(passing.hooks.pass_keys && passing.hooks.events.is_empty());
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
