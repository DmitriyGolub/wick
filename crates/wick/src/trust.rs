//! Which project folders the user trusts. Project skills, commands and `.mcp.json` come from
//! whoever wrote the repository, so wick offers them only inside a trusted folder: one listed in
//! `[trust] projects` (or the older `[mcp] trusted_projects`) of the user config, or one the user
//! trusted when wick asked at startup. Hooks never come from a project, trusted or not.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use wick_tools::{Scope, Skills};

use crate::config::Config;
use crate::paths::Paths;

const STATE_FILE: &str = "trusted-projects";
const MCP_FILE: &str = ".mcp.json";

/// The trusted folders, each covering everything inside it.
#[derive(Debug, Clone, Default)]
pub struct Trust {
    folders: Vec<PathBuf>,
}

impl Trust {
    pub fn load(config: &Config, paths: &Paths) -> Self {
        let remembered = std::fs::read_to_string(paths.state.join(STATE_FILE)).unwrap_or_default();
        let listed = config
            .trust
            .projects
            .iter()
            .chain(&config.mcp.trusted_projects)
            .map(|folder| home_expanded(folder));
        let folders = listed
            .chain(remembered.lines().map(PathBuf::from))
            .filter_map(|folder| folder.canonicalize().ok())
            .collect();
        Self { folders }
    }

    pub fn covers(&self, root: &Path) -> bool {
        root.canonicalize()
            .is_ok_and(|root| self.folders.iter().any(|folder| root.starts_with(folder)))
    }
}

/// The skills and commands of this session, the project's own only when the folder is trusted,
/// and whether it is.
pub fn skills(root: &Path, config: &Config, paths: &Paths, interactive: bool) -> (Skills, bool) {
    let home = crate::paths::home();
    let mut skill_folders = paths.skill_folders(root, home.as_deref());
    let mut command_folders = paths.command_folders(root, home.as_deref());
    let found = project_files(root, &skill_folders, &command_folders);
    let trusted = decide(root, config, paths, &found, interactive);
    if !trusted {
        skill_folders.retain(|(_, scope)| *scope == Scope::User);
        command_folders.retain(|(_, scope)| *scope == Scope::User);
    }
    let mut skills = Skills::discover(&skill_folders);
    skills.add_commands(&command_folders);
    if !trusted && !found.is_empty() {
        skills.warnings.push(format!(
            "project files skipped, the folder is not trusted: {}",
            found.join("; ")
        ));
    }
    (skills, trusted)
}

/// Whether the project's own files may load: the folder is trusted already, or the user trusts
/// it now. Print mode cannot ask, so it skips them with one note on stderr.
pub fn decide(
    root: &Path,
    config: &Config,
    paths: &Paths,
    found: &[String],
    interactive: bool,
) -> bool {
    if found.is_empty() {
        return false;
    }
    if Trust::load(config, paths).covers(root) {
        return true;
    }
    let project = project_folder(root);
    if !interactive {
        eprintln!(
            "wick: {} is not trusted, so its own files are skipped ({}); start wick there once \
             to trust it, or add it to [trust] projects in {}",
            project.display(),
            found.join("; "),
            crate::paths::shown_config_file()
        );
        return false;
    }
    let trusted = ask(
        &project,
        found,
        &mut std::io::stdin().lock(),
        &mut std::io::stderr(),
    );
    if trusted && let Err(problem) = remember(paths, &project) {
        eprintln!("wick: {problem}");
    }
    trusted
}

/// What the project at `root` brings itself, one line per kind; empty when nothing.
pub fn project_files(
    root: &Path,
    skill_folders: &[(PathBuf, Scope)],
    command_folders: &[(PathBuf, Scope)],
) -> Vec<String> {
    let only_project = |folders: &[(PathBuf, Scope)]| -> Vec<(PathBuf, Scope)> {
        folders
            .iter()
            .filter(|(_, scope)| *scope == Scope::Project)
            .cloned()
            .collect()
    };
    let mut found = Vec::new();
    let skills = Skills::discover(&only_project(skill_folders));
    let mut commands = Skills::default();
    commands.add_commands(&only_project(command_folders));
    for (kind, list) in [("skills", skills), ("commands", commands)] {
        if !list.list.is_empty() {
            let names: Vec<&str> = list.list.iter().map(|skill| skill.name.as_str()).collect();
            found.push(format!("{kind}: {}", names.join(", ")));
        }
    }
    if root.join(MCP_FILE).is_file() {
        found.push(format!("{MCP_FILE}: MCP servers"));
    }
    found
}

/// The folder a trust answer is about: the repository around `root`, or `root` itself.
pub fn project_folder(root: &Path) -> PathBuf {
    let top = root
        .ancestors()
        .find(|folder| folder.join(".git").exists())
        .unwrap_or(root);
    top.canonicalize().unwrap_or_else(|_| top.to_path_buf())
}

/// Adds `project` to the folders trusted from now on.
pub fn remember(paths: &Paths, project: &Path) -> Result<(), String> {
    let file = paths.state.join(STATE_FILE);
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(&paths.state)?;
        let mut output = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&file)?;
        writeln!(output, "{}", project.display())
    };
    write().map_err(|error| format!("cannot write {}: {error}", file.display()))
}

/// Asks once whether to trust `project`, naming what it would load; true on `y` or `yes`.
pub fn ask(
    project: &Path,
    found: &[String],
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> bool {
    let _ = writeln!(
        output,
        "\n  Do you trust the files in {}?\n  This project brings its own:",
        project.display()
    );
    for item in found {
        let _ = writeln!(output, "    - {item}");
    }
    let _ = write!(
        output,
        "  Skills and commands are instructions for the model; .mcp.json starts programs.\n  \
         Trust this folder? [y/N] "
    );
    let _ = output.flush();
    let mut answer = String::new();
    if input.read_line(&mut answer).is_err() {
        return false;
    }
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

pub fn home_expanded(folder: &str) -> PathBuf {
    match (folder.strip_prefix("~/"), crate::paths::home()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(folder),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(base: &Path) -> Paths {
        Paths {
            config: base.join("config"),
            state: base.join("state"),
        }
    }

    #[test]
    fn a_remembered_folder_covers_its_subfolders_only() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("app");
        let inner = project.join("crates/core");
        let other = base.path().join("other");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let paths = paths(base.path());
        assert!(!Trust::load(&Config::default(), &paths).covers(&project));
        remember(&paths, &project).unwrap();
        let trust = Trust::load(&Config::default(), &paths);
        assert!(trust.covers(&project));
        assert!(trust.covers(&inner));
        assert!(!trust.covers(&other));
    }

    #[test]
    fn reads_trust_projects_and_the_older_mcp_list() {
        let base = tempfile::tempdir().unwrap();
        let first = base.path().join("first");
        let second = base.path().join("second");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let config: Config = toml::from_str(&format!(
            "[trust]\nprojects = [{:?}]\n[mcp]\ntrusted_projects = [{:?}]\n",
            first.display().to_string(),
            second.display().to_string()
        ))
        .unwrap();
        let trust = Trust::load(&config, &paths(base.path()));
        assert!(trust.covers(&first));
        assert!(trust.covers(&second));
    }

    #[test]
    fn the_project_folder_is_the_repository_around_the_working_folder() {
        let base = tempfile::tempdir().unwrap();
        let inner = base.path().join("repo/crates/app");
        std::fs::create_dir_all(base.path().join("repo/.git")).unwrap();
        std::fs::create_dir_all(&inner).unwrap();
        assert_eq!(
            project_folder(&inner),
            base.path().join("repo").canonicalize().unwrap()
        );
    }

    #[test]
    fn print_mode_skips_an_untrusted_project_and_keeps_a_trusted_one() {
        let base = tempfile::tempdir().unwrap();
        let project = base.path().join("app");
        let skill = project.join(".claude/skills/deploy");
        std::fs::create_dir_all(&skill).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            "---\ndescription: Ships it\n---\nGo",
        )
        .unwrap();
        std::fs::write(project.join(MCP_FILE), "{}").unwrap();
        std::fs::create_dir_all(project.join(".claude/commands/git")).unwrap();
        std::fs::write(project.join(".claude/commands/git/push.md"), "Push $1").unwrap();
        let skills = vec![(project.join(".claude/skills"), Scope::Project)];
        let commands = vec![(project.join(".claude/commands"), Scope::Project)];
        let found = project_files(&project, &skills, &commands);
        assert_eq!(
            found,
            [
                "skills: deploy",
                "commands: git:push",
                ".mcp.json: MCP servers"
            ]
        );
        let paths = paths(base.path());
        let config = Config::default();
        assert!(!decide(&project, &config, &paths, &found, false));
        assert!(!decide(&project, &config, &paths, &[], false));
        remember(&paths, &project).unwrap();
        assert!(decide(&project, &config, &paths, &found, false));
    }

    #[test]
    fn only_yes_trusts() {
        let found = vec!["skill deploy".to_owned()];
        let mut shown = Vec::new();
        let yes = ask(Path::new("/p"), &found, &mut "Y\n".as_bytes(), &mut shown);
        assert!(yes);
        assert!(String::from_utf8(shown).unwrap().contains("skill deploy"));
        assert!(!ask(
            Path::new("/p"),
            &found,
            &mut "\n".as_bytes(),
            &mut Vec::new()
        ));
        assert!(!ask(
            Path::new("/p"),
            &found,
            &mut "".as_bytes(),
            &mut Vec::new()
        ));
    }
}
