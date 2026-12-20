//! Snapshots for `/undo`: before a turn first changes files, the working folder is saved as a
//! tree in a separate git repository in wick's state folder. The project's own git is never
//! touched.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const ALWAYS_SKIPPED: &str =
    ".git/\nnode_modules/\ntarget/\n.venv/\n__pycache__/\n.next/\n.gradle/\n";

/// Where each turn started: how many messages to keep, and the files then, once saved.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    keep: usize,
    tree: Option<String>,
}

/// What `/undo` would do to the files: `A` created by the turn (deleted on undo), `M` changed and
/// `D` deleted (both brought back).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub keep: usize,
    pub files: Vec<(char, String)>,
    pub saved: bool,
}

pub struct Checkpoints {
    git_dir: PathBuf,
    root: PathBuf,
    marks: Vec<Mark>,
}

impl Checkpoints {
    /// `git_dir` holds the snapshots of the project at `root`; it is created on first use.
    pub fn new(git_dir: PathBuf, root: PathBuf) -> Self {
        Self {
            git_dir,
            root,
            marks: Vec::new(),
        }
    }

    pub fn begin_turn(&mut self, keep: usize) {
        self.marks.push(Mark { keep, tree: None });
    }

    /// Saves the files once per turn, before the first edit, write or command.
    pub fn before_change(&mut self) {
        if self.marks.last().is_some_and(|mark| mark.tree.is_none()) {
            let tree = self.snapshot();
            if let Some(mark) = self.marks.last_mut() {
                mark.tree = tree;
            }
        }
    }

    /// Forgets turns that a new conversation or a summary made meaningless.
    pub fn clear(&mut self) {
        self.marks.clear();
    }

    pub fn plan(&self) -> Option<Plan> {
        let mark = self.marks.last()?;
        let files = match &mark.tree {
            Some(tree) => self.changes(tree).unwrap_or_default(),
            None => Vec::new(),
        };
        Some(Plan {
            keep: mark.keep,
            files,
            saved: mark.tree.is_some(),
        })
    }

    /// Puts the files back as they were before the last turn and drops that turn's mark.
    pub fn undo(&mut self) -> Option<Plan> {
        let plan = self.plan()?;
        let mark = self.marks.pop()?;
        if let Some(tree) = &mark.tree {
            let restored: Vec<&str> = plan
                .files
                .iter()
                .filter(|(status, _)| *status != 'A')
                .map(|(_, path)| path.as_str())
                .collect();
            if !restored.is_empty() {
                let mut arguments = vec!["checkout", tree.as_str(), "--"];
                arguments.extend(restored);
                self.git(&arguments)?;
            }
            for (_, path) in plan.files.iter().filter(|(status, _)| *status == 'A') {
                let _ = std::fs::remove_file(self.root.join(path));
            }
            self.git(&["add", "-A"]);
        }
        Some(plan)
    }

    fn snapshot(&self) -> Option<String> {
        if !self.git_dir.join("HEAD").exists() {
            std::fs::create_dir_all(&self.git_dir).ok()?;
            run_git(
                &["init", "-q", "--bare", &self.git_dir.to_string_lossy()],
                &self.root,
            )?;
            let info = self.git_dir.join("info");
            std::fs::create_dir_all(&info).ok()?;
            std::fs::write(info.join("exclude"), ALWAYS_SKIPPED).ok()?;
        }
        self.git(&["add", "-A"])?;
        self.git(&["write-tree"])
    }

    fn changes(&self, tree: &str) -> Option<Vec<(char, String)>> {
        self.git(&["add", "-A"])?;
        let listing = self.git(&["diff", "--cached", "--name-status", "--no-renames", tree])?;
        Some(
            listing
                .lines()
                .filter_map(|line| {
                    let (status, path) = line.split_once('\t')?;
                    Some((status.chars().next()?, path.to_owned()))
                })
                .collect(),
        )
    }

    fn git(&self, arguments: &[&str]) -> Option<String> {
        let mut full = vec![
            format!("--git-dir={}", self.git_dir.display()),
            format!("--work-tree={}", self.root.display()),
        ];
        full.extend(arguments.iter().map(|argument| (*argument).to_owned()));
        let full: Vec<&str> = full.iter().map(String::as_str).collect();
        run_git(&full, &self.root)
    }
}

fn run_git(arguments: &[&str], folder: &Path) -> Option<String> {
    let output = Command::new("git")
        .args(["-c", "core.autocrlf=false", "-c", "core.quotepath=false"])
        .args(arguments)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output.status.success().then(|| {
        String::from_utf8_lossy(&output.stdout)
            .trim_end()
            .to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_brings_back_changed_and_deleted_files_and_removes_new_ones() {
        let base = std::env::temp_dir().join(format!("wick-undo-{}", std::process::id()));
        let root = base.join("project");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("kept.txt"), "before").unwrap();
        std::fs::write(root.join("gone.txt"), "here").unwrap();
        let mut checkpoints = Checkpoints::new(base.join("shadow"), root.clone());
        checkpoints.begin_turn(3);
        checkpoints.before_change();
        std::fs::write(root.join("kept.txt"), "after").unwrap();
        std::fs::remove_file(root.join("gone.txt")).unwrap();
        std::fs::write(root.join("new.txt"), "fresh").unwrap();
        let plan = checkpoints.plan().unwrap();
        assert_eq!(plan.keep, 3);
        assert_eq!(
            plan.files,
            [
                ('D', "gone.txt".to_owned()),
                ('M', "kept.txt".to_owned()),
                ('A', "new.txt".to_owned())
            ]
        );
        checkpoints.undo().unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("kept.txt")).unwrap(),
            "before"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("gone.txt")).unwrap(),
            "here"
        );
        assert!(!root.join("new.txt").exists());
        assert!(checkpoints.plan().is_none());
        std::fs::remove_dir_all(base).unwrap();
    }
}
