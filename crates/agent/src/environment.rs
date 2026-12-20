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

const GIT_STATUS_LINES: usize = 20;
const GIT_COMMITS: &str = "-5";

fn git_output(root: &Path, arguments: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(arguments)
        .current_dir(root)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned()
    })
}

/// Branch, changed files and the last commits, cut so a dirty repository can't flood the prompt.
fn git_summary(root: &Path) -> String {
    let Some(status) = git_output(root, &["status", "--short", "--branch"]) else {
        return String::new();
    };
    let lines: Vec<&str> = status.lines().collect();
    let mut summary = lines
        .iter()
        .take(GIT_STATUS_LINES)
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    if lines.len() > GIT_STATUS_LINES {
        let _ = write!(
            summary,
            "\n... {} more changed files",
            lines.len() - GIT_STATUS_LINES
        );
    }
    if let Some(log) =
        git_output(root, &["log", "--oneline", GIT_COMMITS]).filter(|log| !log.is_empty())
    {
        let _ = write!(summary, "\nrecent commits:\n{log}");
    }
    summary
}

impl Environment {
    /// The facts of this machine and project; `date` comes from the caller's clock.
    pub fn detect(root: PathBuf, date: String) -> Self {
        let shell = std::env::var("SHELL")
            .ok()
            .and_then(|path| path.rsplit('/').next().map(str::to_owned));
        Self {
            git: git_summary(&root),
            root,
            operating_system: std::env::consts::OS.into(),
            shell: shell.unwrap_or_else(|| {
                if cfg!(windows) {
                    "powershell".into()
                } else {
                    "sh".into()
                }
            }),
            date,
        }
    }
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
