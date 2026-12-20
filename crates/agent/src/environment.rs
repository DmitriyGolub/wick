use std::fmt::Write;
use std::path::{Path, PathBuf};

/// Per folder, the first of these that exists; `AGENTS.override.md` replaces `AGENTS.md` there,
/// as in Codex.
const RULE_FILES: &[&str] = &["AGENTS.override.md", "AGENTS.md", "CLAUDE.md"];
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

/// The prompt for the whole session. `skills` is the list of skill names and descriptions; it
/// comes last and is built once, so the start stays the same from turn to turn.
pub fn system_prompt(environment: &Environment, project_rules: &str, skills: &str) -> String {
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
    if !skills.is_empty() {
        prompt.push('\n');
        prompt.push_str(skills);
        prompt.push('\n');
    }
    prompt
}

/// The rules for work in `root`: one file per folder from the repository root down to `root`,
/// outer first, so the nearest folder has the last word (agents.md, Codex). Cut at 32 KB.
pub fn project_rules(root: &Path) -> String {
    let top = root
        .ancestors()
        .find(|folder| folder.join(".git").exists())
        .unwrap_or(root);
    let mut folders: Vec<&Path> = root
        .ancestors()
        .take_while(|folder| folder.starts_with(top))
        .collect();
    folders.reverse();
    let found: Vec<(PathBuf, String)> = folders
        .iter()
        .filter_map(|folder| {
            RULE_FILES.iter().find_map(|name| {
                let path = folder.join(name);
                std::fs::read_to_string(&path).ok().map(|text| (path, text))
            })
        })
        .collect();
    let mut text = match found.as_slice() {
        [] => return String::new(),
        [(_, only)] => only.clone(),
        many => many
            .iter()
            .map(|(path, text)| {
                let shown = path.strip_prefix(top).unwrap_or(path);
                let shown = shown.to_string_lossy().replace('\\', "/");
                format!("# {shown}\n\n{}", text.trim_end())
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
    };
    if text.len() > RULES_LIMIT {
        text.truncate(text.floor_char_boundary(RULES_LIMIT));
        text.push_str("\n[rules cut at 32 KB]");
    }
    text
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
        let prompt = system_prompt(&environment, "use tabs", "");
        assert!(prompt.contains("- project: /work/app") && prompt.ends_with("use tabs\n"));
        let with_skills = system_prompt(&environment, "use tabs", "Skills:\n- pdf: PDFs");
        assert!(with_skills.starts_with(&prompt) && with_skills.ends_with("- pdf: PDFs\n"));
    }

    #[test]
    fn rules_gather_from_the_repository_root_down_and_override_wins() {
        let base = std::env::temp_dir().join(format!("wick-rules-{}", std::process::id()));
        let inner = base.join("crates/app");
        std::fs::create_dir_all(base.join(".git")).unwrap();
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(base.join("AGENTS.md"), "use tabs").unwrap();
        std::fs::write(inner.join("AGENTS.md"), "app rules").unwrap();
        std::fs::write(inner.join("AGENTS.override.md"), "override rules").unwrap();
        assert_eq!(
            project_rules(&inner),
            "# AGENTS.md\n\nuse tabs\n\n# crates/app/AGENTS.override.md\n\noverride rules"
        );
        assert_eq!(project_rules(&base), "use tabs");
        std::fs::remove_dir_all(base).unwrap();
    }
}
