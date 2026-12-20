//! A small table of the context sizes of well-known model families, for servers that do not
//! say.

/// Families by a part of their name, the more specific first, with their context in tokens.
const KNOWN: &[(&str, u64)] = &[
    ("claude", 200_000),
    ("gpt-4.1", 1_047_576),
    ("gpt-4o", 128_000),
    ("gpt-5", 400_000),
    ("gpt-oss", 131_072),
    ("o3", 200_000),
    ("o4-mini", 200_000),
    ("gemini", 1_048_576),
    ("deepseek", 128_000),
    ("qwen3-coder", 262_144),
    ("qwen3.5", 262_144),
    ("qwen3.6", 262_144),
    ("qwen", 131_072),
    ("kimi-k2", 262_144),
    ("glm-4.5", 128_000),
    ("glm", 200_000),
    ("grok-4", 256_000),
    ("devstral", 128_000),
    ("mistral", 128_000),
];

/// The usual context size of a well-known model family, matched by name.
pub fn known_window(model: &str) -> Option<u64> {
    let name = model.to_ascii_lowercase();
    let name = name.rsplit('/').next().unwrap_or(&name);
    KNOWN
        .iter()
        .find(|(family, _)| name.contains(family))
        .map(|(_, window)| *window)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_window_of_common_families() {
        assert_eq!(known_window("anthropic/claude-sonnet-4.5"), Some(200_000));
        assert_eq!(known_window("qwen/qwen3.5-9b"), Some(262_144));
        assert_eq!(known_window("gpt-4o-mini"), Some(128_000));
        assert_eq!(known_window("openai/gpt-oss-120b"), Some(131_072));
        assert_eq!(known_window("my-own-model"), None);
    }
}
