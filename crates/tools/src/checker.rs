//! A note after a `write` or `edit` of a file that configures a check: a lint, the type checker
//! or the test runner. A model that cannot make the code pass sometimes loosens the check
//! instead, which hides the problem the check exists to show.

use std::path::Path;

/// Names, or the start of names, of files that configure a check.
const CHECKER_FILES: [&str; 12] = [
    "eslint.config.",
    ".eslintrc",
    "tsconfig",
    "vitest.config.",
    "jest.config.",
    "biome.json",
    ".prettierrc",
    "ruff.toml",
    ".golangci.",
    "clippy.toml",
    "rustfmt.toml",
    ".flake8",
];

const NOTE: &str = "[wick: this file configures a check. Loosening it (more ignores, rules turned off, files excluded) hides the problems the check reports; fix the code instead, unless the user asked to change the check.]";

/// The note for `file` when it configures a check.
pub fn note(file: &Path) -> Option<&'static str> {
    let name = file.file_name()?.to_str()?;
    CHECKER_FILES
        .iter()
        .any(|start| name.starts_with(start))
        .then_some(NOTE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_configs_get_the_note_and_code_does_not() {
        assert_eq!(note(Path::new("eslint.config.mjs")), Some(NOTE));
        assert_eq!(note(Path::new("app/tsconfig.app.json")), Some(NOTE));
        assert_eq!(note(Path::new("vitest.config.ts")), Some(NOTE));
        assert_eq!(note(Path::new("src/config.ts")), None);
        assert_eq!(note(Path::new("vite.config.ts")), None);
    }
}
