use super::*;

fn entry(id: &str, window: Option<u64>) -> ModelEntry {
    ModelEntry {
        loaded: None,
        id: id.into(),
        window,
        chats: true,
    }
}

fn listings() -> Vec<Listing> {
    vec![
        (
            "openrouter".into(),
            vec![
                entry("qwen/qwen3-coder", Some(262_144)),
                entry("anthropic/claude-opus-5-5", Some(1_000_000)),
                entry("anthropic/claude-sonnet-5", None),
            ],
        ),
        ("ollama".into(), vec![entry("qwen3:8b", Some(40_960))]),
        ("groq".into(), Vec::new()),
    ]
}

fn known(provider: &str) -> bool {
    ["openrouter", "ollama", "groq", "openai"].contains(&provider)
}

#[test]
fn switches_to_an_exact_name_or_the_only_match() {
    let current = "ollama/qwen3:8b";
    let switch = |wanted: &str| pick(&listings(), current, wanted, known).switch;
    assert_eq!(switch("qwen3:8b").as_deref(), Some("ollama/qwen3:8b"));
    assert_eq!(
        switch("openrouter/qwen/qwen3-coder").as_deref(),
        Some("openrouter/qwen/qwen3-coder")
    );
    assert_eq!(
        switch("OPUS").as_deref(),
        Some("openrouter/anthropic/claude-opus-5-5")
    );
    assert_eq!(
        switch("groq/llama-4").as_deref(),
        Some("groq/llama-4"),
        "a provider that did not answer is trusted"
    );
}

#[test]
fn lists_every_match_across_providers() {
    let found = pick(&listings(), "ollama/qwen3:8b", "qwen", known);
    assert_eq!(found.switch, None);
    assert_eq!(
        found.choices,
        ["openrouter/qwen/qwen3-coder", "ollama/qwen3:8b"]
    );
    assert_eq!(found.lines[0], "openrouter");
    assert_eq!(found.lines[1], "    1  qwen/qwen3-coder  · 256K context");
    assert_eq!(found.lines[3], "✓   2  qwen3:8b  · 40K context");
    let none = pick(&listings(), "ollama/qwen3:8b", "mistral", known);
    assert!(none.choices.is_empty() && none.lines[0].contains("no model matches"));
}

#[test]
fn a_silent_server_takes_a_full_name_as_it_is() {
    let silent = vec![("local".to_owned(), Vec::new())];
    let found = pick(&silent, "local/old", "local/qwen/qwen3.5-9b", known);
    assert_eq!(found.switch.as_deref(), Some("local/qwen/qwen3.5-9b"));
}

#[test]
fn a_bare_name_no_provider_listed_keeps_the_model() {
    let silent = vec![("local".to_owned(), Vec::new())];
    let found = pick(&silent, "local/old", "zzz", known);
    assert_eq!(found.switch, None);
    assert!(found.lines[0].contains("zzz was not found; still on local/old"));
    assert!(found.lines[0].contains("/model local/zzz switches anyway"));
}

#[test]
fn the_full_list_is_cut_per_provider() {
    let many: Vec<ModelEntry> = (0..30)
        .map(|number| entry(&format!("model-{number}"), None))
        .collect();
    let found = layout(&[("openai".into(), many.clone())], "", false);
    assert_eq!(found.choices.len(), MODELS_PER_PROVIDER);
    assert!(found.lines.iter().any(|line| line.contains("5 more")));
    let filtered = layout(&[("openai".into(), many)], "", true);
    assert_eq!(filtered.choices.len(), 30);
}

#[test]
fn windows_read_short() {
    assert_eq!(window_label(131_072), "128K");
    assert_eq!(window_label(200_000), "200K");
    assert_eq!(window_label(1_048_576), "1M");
    assert_eq!(window_label(1_000_000), "1M");
    assert_eq!(window_label(2_000_000), "2M");
    assert_eq!(window_label(40_960), "40K");
}

#[test]
fn the_list_under_the_input_names_every_model_with_its_notes() {
    let mut all = listings();
    all[1].1[0].loaded = Some(true);
    let choices = list_choices(&all, "openrouter/qwen/qwen3-coder");
    let shown: Vec<(String, String)> = choices
        .into_iter()
        .map(|choice| (choice.name, choice.hint))
        .collect();
    assert_eq!(
        shown,
        [
            (
                "openrouter/qwen/qwen3-coder".into(),
                "✓ current · 256K context".into()
            ),
            (
                "openrouter/anthropic/claude-opus-5-5".into(),
                "1M context".into()
            ),
            ("openrouter/anthropic/claude-sonnet-5".into(), String::new()),
            ("ollama/qwen3:8b".into(), "loaded · 40K context".into()),
        ]
    );
    let empty = list_choices(&[], "x/y");
    assert!(empty[0].name.is_empty() && empty[0].hint.contains("wick login"));
}
