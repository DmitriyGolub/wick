use std::path::Path;

/// Which of our crates each crate may depend on. Dependencies only point down this list.
const ALLOWED: &[(&str, &[&str])] = &[
    (
        "wick",
        &[
            "wick-plugins",
            "wick-agent",
            "wick-tools",
            "wick-wire",
            "wick-protocol",
        ],
    ),
    (
        "plugins",
        &["wick-agent", "wick-tools", "wick-wire", "wick-protocol"],
    ),
    ("tools", &["wick-wire"]),
    ("agent", &["wick-wire", "wick-protocol"]),
    ("wire", &[]),
    ("protocol", &[]),
];

pub fn check(root: &Path) -> Result<(), String> {
    let mut errors = Vec::new();
    for (krate, allowed) in ALLOWED {
        let manifest = root.join("crates").join(krate).join("Cargo.toml");
        let text = std::fs::read_to_string(&manifest)
            .map_err(|error| format!("{}: {error}", manifest.display()))?;
        for dependency in our_dependencies(&text) {
            if !allowed.contains(&dependency.as_str()) {
                errors.push(format!("  {krate} must not depend on {dependency}"));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn our_dependencies(manifest: &str) -> Vec<String> {
    manifest
        .lines()
        .filter_map(|line| line.split(['.', '=', ' ']).next())
        .filter(|name| name.starts_with("wick-"))
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_workspace_dependencies_only() {
        let manifest =
            "name = \"wick-tools\"\n[dependencies]\nwick-wire.workspace = true\nserde = \"1\"\n";
        assert_eq!(our_dependencies(manifest), ["wick-wire"]);
    }
}
