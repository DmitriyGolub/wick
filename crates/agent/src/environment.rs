use std::fmt::Write;
use std::path::{Path, PathBuf};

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
    let (status, log) = std::thread::scope(|scope| {
        let log = scope.spawn(|| git_output(root, &["log", "--oneline", GIT_COMMITS]));
        let status = git_output(root, &["status", "--short", "--branch"]);
        (status, log.join().ok().flatten())
    });
    let Some(status) = status else {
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
    if let Some(log) = log.filter(|log| !log.is_empty()) {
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

/// The prompt for the whole session. `skills` is the list of skill names and descriptions; it
/// comes last and is built once, so the start stays the same from turn to turn.
pub fn system_prompt(environment: &Environment, rules: &str, skills: &str) -> String {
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
    prompt.push_str(&rules_and_skills(rules, skills));
    prompt
}

const RULES_HEADING: &str = "\nRules from the user (follow them):\n\n";

fn rules_and_skills(rules: &str, skills: &str) -> String {
    let mut text = String::new();
    if !rules.is_empty() {
        text.push_str(RULES_HEADING);
        text.push_str(rules);
        text.push('\n');
    }
    if !skills.is_empty() {
        text.push('\n');
        text.push_str(skills);
        text.push('\n');
    }
    text
}

/// `prompt`, made by [`system_prompt`] with `skills`, with its rules replaced by `rules`, for
/// `/memory` after a rule file changed.
pub fn with_rules(prompt: &str, rules: &str, skills: &str) -> String {
    let old_skills = rules_and_skills("", skills);
    let start = prompt
        .find(RULES_HEADING)
        .or_else(|| {
            (!skills.is_empty())
                .then(|| prompt.rfind(&old_skills))
                .flatten()
        })
        .unwrap_or(prompt.len());
    format!("{}{}", &prompt[..start], rules_and_skills(rules, skills))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_replaced_in_place_and_the_skills_stay_last() {
        let environment = Environment {
            root: PathBuf::from("/work/app"),
            operating_system: "macos".into(),
            shell: "zsh".into(),
            date: "2026-12-20".into(),
            git: String::new(),
        };
        let skills = "Skills:\n- review";
        let with = system_prompt(&environment, "use tabs", skills);
        let without = system_prompt(&environment, "", skills);
        let changed = system_prompt(&environment, "use spaces", skills);
        assert_eq!(with_rules(&with, "use spaces", skills), changed);
        assert_eq!(with_rules(&without, "use spaces", skills), changed);
        assert_eq!(with_rules(&with, "", skills), without);
        let bare = system_prompt(&environment, "", "");
        assert_eq!(
            with_rules(&bare, "x", ""),
            system_prompt(&environment, "x", "")
        );
    }

    #[test]
    fn prompt_carries_environment_and_rules() {
        let environment = Environment {
            root: PathBuf::from("/work/app"),
            operating_system: "macos".into(),
            shell: "zsh".into(),
            date: "2026-12-20".into(),
            git: String::new(),
        };
        let prompt = system_prompt(&environment, "use tabs", "");
        assert!(prompt.contains("- project: /work/app") && prompt.ends_with("use tabs\n"));
        let with_skills = system_prompt(&environment, "use tabs", "Skills:\n- pdf: PDFs");
        assert!(with_skills.starts_with(&prompt) && with_skills.ends_with("- pdf: PDFs\n"));
    }
}
