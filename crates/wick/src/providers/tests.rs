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
