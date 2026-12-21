use std::path::{Path, PathBuf};

use wick_tools::Scope;

/// Skill folders inside a project folder, in the order they are searched: the shared
/// `.agents/skills` (Codex, Gemini CLI, opencode, Cursor), wick's own, then Claude Code's.
const PROJECT_SKILLS: [&str; 3] = [".agents/skills", ".wick/skills", ".claude/skills"];
/// The same in the home folder; wick's own lives in the config folder instead.
const HOME_SKILLS: [&str; 2] = [".agents/skills", ".claude/skills"];

/// Custom slash command folders: Claude Code's in the project and home, Codex prompts in home.
const PROJECT_COMMANDS: [&str; 1] = [".claude/commands"];
const HOME_COMMANDS: [&str; 1] = [".claude/commands"];

/// Where wick keeps its config and its state.
#[derive(Debug, Clone)]
pub struct Paths {
    pub config: PathBuf,
    pub state: PathBuf,
}

impl Paths {
    pub fn detect() -> Self {
        if let Some(home) = env_path("WICK_HOME") {
            return Self {
                config: home.join("config"),
                state: home.join("state"),
            };
        }
        if cfg!(windows) {
            let roaming = env_path("APPDATA").unwrap_or_else(|| PathBuf::from("."));
            let local = env_path("LOCALAPPDATA").unwrap_or_else(|| roaming.clone());
            return Self {
                config: roaming.join("wick"),
                state: local.join("wick"),
            };
        }
        let home = env_path("HOME").unwrap_or_else(|| PathBuf::from("."));
        let config = env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        let state = env_path("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local/state"));
        Self {
            config: config.join("wick"),
            state: state.join("wick"),
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.config.join("config.toml")
    }

    pub fn sessions(&self, project_key: &str) -> PathBuf {
        self.state.join("sessions").join(project_key)
    }

    /// The separate git repository with `/undo` snapshots of one project.
    pub fn snapshots(&self, root: &Path) -> PathBuf {
        self.state.join("snapshots").join(project_key(root))
    }

    /// The session files of the project at `root`.
    pub fn project_sessions(&self, root: &Path) -> PathBuf {
        self.sessions(&project_key(root))
    }

    /// The prompts typed in the project at `root`, one JSON string per line.
    pub fn input_history(&self, root: &Path) -> PathBuf {
        self.state
            .join("history")
            .join(format!("{}.jsonl", project_key(root)))
    }

    /// The user's own rule files, read before the project's: wick's, then Codex's and Claude
    /// Code's, as each agent keeps them.
    pub fn user_rule_files(&self, home: Option<&Path>) -> Vec<PathBuf> {
        let mut files = vec![self.config.join("AGENTS.md")];
        let codex = env_path("CODEX_HOME").or_else(|| home.map(|home| home.join(".codex")));
        files.extend(codex.map(|codex| codex.join("AGENTS.md")));
        files.extend(home.map(|home| home.join(".claude/CLAUDE.md")));
        files
    }

    /// The model last chosen with `/model`, for a start without `-m` or a configured model.
    pub fn last_model(&self) -> PathBuf {
        self.state.join("last-model")
    }

    /// The command `/statusline` chose, for the next start.
    pub fn statusline(&self) -> PathBuf {
        self.state.join("statusline")
    }

    /// Pasted images, named by a hash of their bytes.
    pub fn blobs(&self) -> PathBuf {
        self.state.join("blobs")
    }

    pub fn spill(&self) -> PathBuf {
        self.state.join("outputs")
    }

    /// Where skills are looked for, the first found name winning: the project from `root` up to
    /// the repository root, nearest first, then `skills` in the config folder and the home
    /// folders other agents share.
    pub fn skill_folders(&self, root: &Path, home: Option<&Path>) -> Vec<(PathBuf, Scope)> {
        let mut folders = project_folders(root, home, &PROJECT_SKILLS);
        folders.push((self.config.join("skills"), Scope::User));
        if let Some(home) = home {
            folders.extend(HOME_SKILLS.map(|inside| (home.join(inside), Scope::User)));
        }
        folders
    }

    /// Where custom slash commands are looked for, in the same order as skills; `CODEX_HOME`
    /// moves Codex prompts like it does for Codex.
    pub fn command_folders(&self, root: &Path, home: Option<&Path>) -> Vec<(PathBuf, Scope)> {
        let mut folders = project_folders(root, home, &PROJECT_COMMANDS);
        folders.push((self.config.join("commands"), Scope::User));
        if let Some(home) = home {
            folders.extend(HOME_COMMANDS.map(|inside| (home.join(inside), Scope::User)));
        }
        let codex = env_path("CODEX_HOME").or_else(|| home.map(|home| home.join(".codex")));
        folders.extend(codex.map(|codex| (codex.join("prompts"), Scope::User)));
        folders
    }
}

/// `inside` of every folder from `root` up to the repository root, nearest first; the home
/// folder is never a project.
fn project_folders(root: &Path, home: Option<&Path>, inside: &[&str]) -> Vec<(PathBuf, Scope)> {
    let top = root
        .ancestors()
        .find(|folder| folder.join(".git").exists())
        .unwrap_or(root);
    root.ancestors()
        .take_while(|folder| folder.starts_with(top))
        .filter(|folder| Some(*folder) != home)
        .flat_map(|folder| {
            inside
                .iter()
                .map(move |name| (folder.join(name), Scope::Project))
        })
        .collect()
}

/// The config file as messages name it: under `~` when it is in the home folder.
pub fn shown_config_file() -> String {
    shown(&Paths::detect().config_file())
}

/// `path` as messages name it: under `~` when it is in the home folder.
pub fn shown(path: &Path) -> String {
    match home().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf)) {
        Some(inside) => format!("~/{}", wick_tools::slashed(&inside)),
        None => wick_tools::slashed(path),
    }
}

/// The user's home folder, for the skill folders other agents share.
pub fn home() -> Option<PathBuf> {
    env_path("HOME").or_else(|| env_path("USERPROFILE"))
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Stable short key for a project folder: FNV-1a of the canonical path, 12 hex digits.
pub fn project_key(root: &Path) -> String {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in canonical.to_string_lossy().bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{:012x}", hash & 0xffff_ffff_ffff)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skill_folders_go_from_the_nearest_project_folder_to_home() {
        let base = std::env::temp_dir().join(format!("wick-skill-folders-{}", std::process::id()));
        let top = base.join("repo");
        let inner = top.join("crates/app");
        std::fs::create_dir_all(top.join(".git")).unwrap();
        std::fs::create_dir_all(&inner).unwrap();
        let paths = Paths {
            config: base.join("config/wick"),
            state: base.join("state"),
        };
        let home = base.join("home");
        let folders = paths.skill_folders(&inner, Some(&home));
        let shown: Vec<String> = folders
            .iter()
            .map(|(path, _)| wick_tools::slashed(path.strip_prefix(&base).unwrap()))
            .collect();
        assert_eq!(shown.len(), 12);
        assert_eq!(shown[0], "repo/crates/app/.agents/skills");
        assert_eq!(shown[8], "repo/.claude/skills");
        assert_eq!(
            shown[9..],
            [
                "config/wick/skills",
                "home/.agents/skills",
                "home/.claude/skills"
            ]
        );
        assert_eq!(folders[8].1, Scope::Project);
        assert_eq!(folders[9].1, Scope::User);
        let at_home = paths.skill_folders(&home, Some(&home));
        assert!(at_home.iter().all(|(_, scope)| *scope == Scope::User));
        let commands = paths.command_folders(&inner, Some(&home));
        assert_eq!(commands[0].0, inner.join(".claude/commands"));
        assert_eq!(commands[2].0, top.join(".claude/commands"));
        assert_eq!(commands[3].0, base.join("config/wick/commands"));
        assert_eq!(commands.len(), 6);
        std::fs::remove_dir_all(base).unwrap();
    }
}
