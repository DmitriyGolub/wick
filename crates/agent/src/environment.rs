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
    /// The names at the top of the project, folders ending in `/`, cut with [`fit_files`].
    pub files: Vec<String>,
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
            files: top_files(&root),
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

/// The files and folders right under `root`, sorted, without `.git`: a model that sees them
/// does not search folders around the project for its files or make up its own.
fn top_files(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            (name != ".git").then(|| if folder { format!("{name}/") } else { name })
        })
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// As many of `names` as fit in `characters`, and a last entry that counts the rest.
pub fn fit_files(names: Vec<String>, characters: usize) -> Vec<String> {
    let mut used = 0;
    let fitting = names
        .iter()
        .take_while(|name| {
            used += name.len() + 2;
            used <= characters
        })
        .count();
    let left = names.len() - fitting;
    let mut kept: Vec<String> = names.into_iter().take(fitting).collect();
    if left > 0 {
        kept.push(format!("and {left} more"));
    }
    kept
}

/// The prompt for the whole session, built once so it stays the same from turn to turn. What
/// changes most between sessions goes last: the rules and the skill list, then the git state.
pub fn system_prompt(environment: &Environment, rules: &str, skills: &str) -> String {
    let mut prompt = String::from(BASE_PROMPT);
    let files = if environment.files.is_empty() {
        "(empty)".to_owned()
    } else {
        environment.files.join(", ")
    };
    let _ = write!(
        prompt,
        "\nProject: {}\nIn the project: {files}\nSystem: {}, shell {}, date {}\n",
        environment.root.display(),
        environment.operating_system,
        environment.shell,
        environment.date
    );
    prompt.push_str(&rules_and_skills(rules, skills));
    if !environment.git.is_empty() {
        prompt.push_str(GIT_HEADING);
        prompt.push_str(&environment.git);
        prompt.push('\n');
    }
    prompt
}

const RULES_HEADING: &str = "\nRules from the user (follow them):\n\n";
const GIT_HEADING: &str = "\nGit at the start of the session:\n";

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

/// Where the git block of `prompt` starts, or its end without one.
fn git_start(prompt: &str) -> usize {
    prompt.rfind(GIT_HEADING).unwrap_or(prompt.len())
}

/// `prompt`, made by [`system_prompt`] with `skills`, with its rules replaced by `rules`, for
/// `/memory` after a rule file changed.
pub fn with_rules(prompt: &str, rules: &str, skills: &str) -> String {
    let (head, git) = prompt.split_at(git_start(prompt));
    let old_skills = rules_and_skills("", skills);
    let start = head
        .find(RULES_HEADING)
        .or_else(|| {
            (!skills.is_empty())
                .then(|| head.rfind(&old_skills))
                .flatten()
        })
        .unwrap_or(head.len());
    format!("{}{}{git}", &head[..start], rules_and_skills(rules, skills))
}

/// The lines of `prompt` that hold the moment its session started: the project line with the
/// date, and the git block. A resumed session puts them back with [`with_session_facts`], so
/// its prompt, and the server's cache of it, stays the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionFacts {
    pub project: String,
    pub git: String,
}

fn project_lines(prompt: &str) -> Option<std::ops::Range<usize>> {
    let start = BASE_PROMPT.len();
    let rest = prompt.strip_prefix(BASE_PROMPT)?;
    let system = rest.find("\nSystem: ")? + 1;
    let end = system + rest[system..].find('\n')? + 1;
    Some(start..start + end)
}

pub fn session_facts(prompt: &str) -> Option<SessionFacts> {
    let project = project_lines(prompt)?;
    Some(SessionFacts {
        project: prompt[project].to_owned(),
        git: prompt[git_start(prompt)..].to_owned(),
    })
}

/// `prompt` with the project line and git block of `facts`; unchanged when it has no
/// project line, as a prompt of another wick version may not.
pub fn with_session_facts(prompt: &str, facts: &SessionFacts) -> String {
    let Some(project) = project_lines(prompt) else {
        return prompt.to_owned();
    };
    let middle = &prompt[project.end..git_start(prompt)];
    format!(
        "{}{}{middle}{}",
        &prompt[..project.start],
        facts.project,
        facts.git
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn environment(date: &str, git: &str) -> Environment {
        Environment {
            root: PathBuf::from("/work/app"),
            operating_system: "macos".into(),
            shell: "zsh".into(),
            date: date.into(),
            git: git.into(),
            files: vec!["src/".into(), "Cargo.toml".into()],
        }
    }

    #[test]
    fn rules_are_replaced_in_place_and_the_git_state_stays_last() {
        for git in ["", "## main\n M a.rs"] {
            let environment = environment("2026-12-20", git);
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
    }

    #[test]
    fn prompt_carries_environment_and_rules() {
        let environment = environment("2026-12-20", "");
        let prompt = system_prompt(&environment, "use tabs", "");
        assert!(prompt.contains("Project: /work/app\n") && prompt.ends_with("use tabs\n"));
        let with_skills = system_prompt(&environment, "use tabs", "Skills:\n- pdf: PDFs");
        assert!(with_skills.starts_with(&prompt) && with_skills.ends_with("- pdf: PDFs\n"));
    }

    #[test]
    fn the_project_listing_names_folders_and_counts_what_did_not_fit() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(folder.path().join(".git")).unwrap();
        std::fs::create_dir_all(folder.path().join("app")).unwrap();
        std::fs::write(folder.path().join("sample.txt"), "a").unwrap();
        std::fs::write(folder.path().join("Main.py"), "").unwrap();
        let names = top_files(folder.path());
        assert_eq!(names, ["app/", "Main.py", "sample.txt"]);
        assert_eq!(fit_files(names.clone(), 100), names);
        assert_eq!(fit_files(names, 15), ["app/", "Main.py", "and 1 more"]);
        let prompt = system_prompt(&environment("2026-12-20", ""), "", "");
        assert!(prompt.contains("Project: /work/app\nIn the project: src/, Cargo.toml\nSystem: "));
    }

    #[test]
    fn a_resumed_prompt_gets_back_the_date_and_git_state_it_started_with() {
        let first = system_prompt(&environment("2026-12-20", "## main"), "use tabs", "Skills:");
        let facts = session_facts(&first).unwrap();
        for git in ["", "## main\n M a.rs\nrecent commits:\nabc fix"] {
            let later = system_prompt(&environment("2026-12-21", git), "use tabs", "Skills:");
            assert_eq!(with_session_facts(&later, &facts), first);
        }
        let changed_rules = system_prompt(&environment("2026-12-21", ""), "use spaces", "");
        let resumed = with_session_facts(&changed_rules, &facts);
        assert!(resumed.contains("date 2026-12-20") && resumed.contains("use spaces"));
        assert!(resumed.ends_with("Git at the start of the session:\n## main\n"));
        assert_eq!(
            with_session_facts("an older prompt", &facts),
            "an older prompt"
        );
    }
}
