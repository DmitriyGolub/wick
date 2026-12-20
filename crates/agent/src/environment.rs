use std::fmt::Write;
use std::path::{Path, PathBuf};

const RULE_FILES: &[&str] = &["AGENTS.md", "CLAUDE.md"];
const RULES_LIMIT: usize = 32 * 1024;
const BASE_PROMPT: &str = include_str!("prompt.md");

/// Facts about the machine that go into the system prompt. Passed in so tests stay stable.
#[derive(Debug, Clone)]
pub struct Environment {
    pub root: PathBuf,
    pub operating_system: String,
    pub shell: String,
    pub date: String,
    /// `git status` and recent commits at the start of the session, empty outside a repository.
    pub git: String,
}

pub fn system_prompt(environment: &Environment, project_rules: &str) -> String {
    let mut prompt = String::from(BASE_PROMPT);
    let _ = write!(
        prompt,
        "\nEnvironment:\n- project: {}\n- system: {}\n- shell: {}\n- date: {}\n",
        environment.root.display(),
        environment.operating_system,
        environment.shell,
        environment.date
    );
    if !environment.git.is_empty() {
        prompt.push_str("\nGit at the start of the session:\n");
        prompt.push_str(&environment.git);
        prompt.push('\n');
    }
    if !project_rules.is_empty() {
        prompt.push_str("\nProject rules from the user (follow them):\n\n");
        prompt.push_str(project_rules);
        prompt.push('\n');
    }
    prompt
}

/// The first of AGENTS.md or CLAUDE.md in the project root, cut at 32 KB.
pub fn project_rules(root: &Path) -> String {
    let Some(text) = RULE_FILES
        .iter()
        .find_map(|name| std::fs::read_to_string(root.join(name)).ok())
    else {
        return String::new();
    };
    if text.len() <= RULES_LIMIT {
        return text;
    }
    let mut end = RULES_LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n[rules cut at 32 KB]", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_carries_environment_and_rules() {
        let environment = Environment {
            root: PathBuf::from("/work/app"),
            operating_system: "macos".into(),
            shell: "zsh".into(),
            date: "2026-12-20".into(),
            git: String::new(),
        };
        let prompt = system_prompt(&environment, "use tabs");
        assert!(prompt.contains("- project: /work/app") && prompt.ends_with("use tabs\n"));
    }
}
