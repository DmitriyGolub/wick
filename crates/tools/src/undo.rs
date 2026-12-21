//! Snapshots for `/undo`: before a turn first changes files, the working folder is saved as a
//! tree in a separate git repository in wick's state folder. The project's own git is never
//! touched.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ignore::WalkBuilder;

/// A first snapshot of 50 000 files took 1.9 s on an M-series Mac, later ones 0.06 s.
const MOST_FILES: usize = 100_000;
/// Bigger files, such as datasets and videos, are left out of snapshots.
const LARGEST_FILE: u64 = 5 * 1024 * 1024;
const ALWAYS_SKIPPED: &str =
    ".git/\nnode_modules/\ntarget/\n.venv/\n__pycache__/\n.next/\n.gradle/\n";

/// Where each turn started: how many messages to keep, and the files then, once saved.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    keep: usize,
    tree: Option<String>,
    /// Seconds since 1970 when the turn began; unknown for marks saved by older versions.
    started: Option<u64>,
}

/// One turn as the rewind list shows it: where it began, when, and how many files changed
/// since then, when the files were saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnMark {
    pub turns: usize,
    pub keep: usize,
    pub started: Option<std::time::SystemTime>,
    pub files: Option<usize>,
}

/// What `/undo` would do to the files: `A` created by the turn (deleted on undo), `M` changed and
/// `D` deleted (both brought back).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub turns: usize,
    pub keep: usize,
    pub files: Vec<(char, String)>,
    pub saved: bool,
}

pub struct Checkpoints {
    git_dir: PathBuf,
    root: PathBuf,
    marks: Vec<Mark>,
    too_big: Option<bool>,
    large: Vec<String>,
}

impl Checkpoints {
    /// `git_dir` holds the snapshots of the project at `root`; it is created on first use.
    pub fn new(git_dir: PathBuf, root: PathBuf) -> Self {
        Self {
            git_dir,
            root,
            marks: Vec::new(),
            too_big: None,
            large: Vec::new(),
        }
    }

    pub fn begin_turn(&mut self, keep: usize) {
        let started = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|since| since.as_secs());
        self.marks.push(Mark {
            keep,
            tree: None,
            started,
        });
    }

    /// Saves the files once per turn, before the first edit, write or command.
    pub fn before_change(&mut self) {
        if self.marks.last().is_some_and(|mark| mark.tree.is_none()) {
            let tree = if self.is_too_big() {
                None
            } else {
                self.snapshot()
            };
            if let Some(mark) = self.marks.last_mut() {
                mark.tree = tree;
            }
        }
    }

    /// Forgets the last turn's mark, for a turn that was taken back before it changed anything.
    pub fn forget_last(&mut self) {
        if self.marks.last().is_some_and(|mark| mark.tree.is_none()) {
            self.marks.pop();
        }
    }

    /// The turns' marks as JSON, to keep them with the session for `/undo` after a resume.
    pub fn to_json(&self) -> serde_json::Value {
        self.marks
            .iter()
            .map(|mark| {
                serde_json::json!({"keep": mark.keep, "tree": mark.tree, "started": mark.started})
            })
            .collect()
    }

    /// Takes back marks saved by `to_json`, those within a history of `messages` messages.
    pub fn restore(&mut self, saved: &serde_json::Value, messages: usize) {
        self.marks = saved
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|mark| {
                Some(Mark {
                    keep: usize::try_from(mark["keep"].as_u64()?).ok()?,
                    tree: mark["tree"].as_str().map(str::to_owned),
                    started: mark["started"].as_u64(),
                })
            })
            .filter(|mark| mark.keep <= messages)
            .collect();
    }

    /// Forgets turns that a new conversation or a summary made meaningless.
    pub fn clear(&mut self) {
        self.marks.clear();
    }

    /// What undoing the last `turns` turns would do; fewer if there were fewer.
    pub fn plan(&self, turns: usize) -> Option<Plan> {
        let turns = turns.clamp(1, self.marks.len().max(1));
        let first = self.marks.len().checked_sub(turns)?;
        let keep = self.marks.get(first)?.keep;
        let tree = self.marks[first..]
            .iter()
            .find_map(|mark| mark.tree.as_ref());
        let files = tree.and_then(|tree| self.changes(tree)).unwrap_or_default();
        Some(Plan {
            turns,
            keep,
            files,
            saved: tree.is_some(),
        })
    }

    /// Puts the files back as they were before the last `turns` turns and forgets those turns.
    pub fn undo(&mut self, turns: usize) -> Option<Plan> {
        let plan = self.restore_files(turns)?;
        self.forget(plan.turns);
        Some(plan)
    }

    /// Puts the files back as they were before the last `turns` turns; the turns stay, so the
    /// conversation can still go back later.
    pub fn restore_files(&mut self, turns: usize) -> Option<Plan> {
        let plan = self.plan(turns)?;
        let first = self.marks.len() - plan.turns;
        let tree = self.marks[first..]
            .iter()
            .find_map(|mark| mark.tree.clone());
        if let Some(tree) = tree {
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

    /// Forgets the last `turns` turns without touching the files, for a conversation that
    /// went back while the files stay.
    pub fn forget(&mut self, turns: usize) {
        let first = self.marks.len().saturating_sub(turns);
        self.marks.truncate(first);
    }

    /// Every turn that can be taken back, newest first, with the files changed since it began.
    pub fn turns(&self) -> Vec<TurnMark> {
        let staged =
            self.marks.iter().any(|mark| mark.tree.is_some()) && self.git(&["add", "-A"]).is_some();
        let count = self.marks.len();
        (0..count)
            .rev()
            .map(|first| {
                let tree = self.marks[first..]
                    .iter()
                    .find_map(|mark| mark.tree.as_ref());
                let files = tree.filter(|_| staged).and_then(|tree| {
                    let listing =
                        self.git(&["diff", "--cached", "--name-only", "--no-renames", tree])?;
                    Some(listing.lines().count())
                });
                TurnMark {
                    turns: count - first,
                    keep: self.marks[first].keep,
                    started: self.marks[first].started.map(|seconds| {
                        std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)
                    }),
                    files,
                }
            })
            .collect()
    }

    /// A folder with more files than this is not saved, so a turn never stalls on copying it.
    /// The same walk notes the files too big to save.
    pub fn is_too_big(&mut self) -> bool {
        if let Some(too_big) = self.too_big {
            return too_big;
        }
        let skipped: Vec<&str> = ALWAYS_SKIPPED
            .lines()
            .map(|line| line.trim_end_matches('/'))
            .collect();
        let mut files = 0;
        for entry in WalkBuilder::new(&self.root)
            .hidden(false)
            .filter_entry(move |entry| {
                !skipped.contains(&entry.file_name().to_string_lossy().as_ref())
            })
            .build()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        {
            files += 1;
            if files > MOST_FILES {
                break;
            }
            if entry
                .metadata()
                .is_ok_and(|metadata| metadata.len() > LARGEST_FILE)
                && let Ok(relative) = entry.path().strip_prefix(&self.root)
            {
                self.large
                    .push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
        let too_big = files > MOST_FILES;
        self.too_big = Some(too_big);
        too_big
    }

    /// What changed in the files since the first snapshot of this conversation, as a patch;
    /// nothing before the first change.
    pub fn session_diff(&self) -> Option<String> {
        let tree = self.marks.iter().find_map(|mark| mark.tree.as_ref())?;
        self.git(&["add", "-A"])?;
        self.git(&[
            "diff",
            "--cached",
            "--no-renames",
            "--no-ext-diff",
            "--no-color",
            tree,
        ])
    }

    /// How many files were left out of snapshots for their size.
    pub fn large_files(&self) -> usize {
        self.large.len()
    }

    fn snapshot(&self) -> Option<String> {
        if !self.git_dir.join("HEAD").exists() {
            std::fs::create_dir_all(&self.git_dir).ok()?;
            run_git(
                &["init", "-q", "--bare", &self.git_dir.to_string_lossy()],
                &self.root,
            )?;
        }
        let info = self.git_dir.join("info");
        std::fs::create_dir_all(&info).ok()?;
        let mut excluded = String::from(ALWAYS_SKIPPED);
        for path in &self.large {
            excluded.push('/');
            excluded.push_str(path);
            excluded.push('\n');
        }
        std::fs::write(info.join("exclude"), excluded).ok()?;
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
    fn undoing_two_turns_goes_back_to_before_the_first() {
        let base = std::env::temp_dir().join(format!("wick-undo-two-{}", std::process::id()));
        let root = base.join("project");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "one").unwrap();
        let mut checkpoints = Checkpoints::new(base.join("shadow"), root.clone());
        for (keep, text) in [(0, "two"), (2, "three")] {
            checkpoints.begin_turn(keep);
            checkpoints.before_change();
            std::fs::write(root.join("a.txt"), text).unwrap();
        }
        let patch = checkpoints.session_diff().unwrap();
        assert!(patch.contains("-one\n") && patch.contains("+three"));
        let plan = checkpoints.undo(5).unwrap();
        assert_eq!((plan.turns, plan.keep), (2, 0));
        assert_eq!(checkpoints.session_diff(), None);
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "one");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn marks_saved_as_json_undo_after_a_restart() {
        let base = std::env::temp_dir().join(format!("wick-undo-json-{}", std::process::id()));
        let root = base.join("project");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "one").unwrap();
        let mut checkpoints = Checkpoints::new(base.join("shadow"), root.clone());
        checkpoints.begin_turn(2);
        checkpoints.before_change();
        std::fs::write(root.join("a.txt"), "two").unwrap();
        let saved = checkpoints.to_json();
        let mut restarted = Checkpoints::new(base.join("shadow"), root.clone());
        restarted.restore(&saved, 1);
        assert!(restarted.plan(1).is_none());
        restarted.restore(&saved, 4);
        assert_eq!(restarted.undo(1).unwrap().keep, 2);
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "one");
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn files_over_the_size_limit_stay_out_of_snapshots() {
        let base = std::env::temp_dir().join(format!("wick-undo-large-{}", std::process::id()));
        let root = base.join("project");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("small.txt"), "a").unwrap();
        std::fs::write(root.join("big.bin"), vec![0_u8; 6 * 1024 * 1024]).unwrap();
        let mut checkpoints = Checkpoints::new(base.join("shadow"), root.clone());
        checkpoints.begin_turn(0);
        checkpoints.before_change();
        assert_eq!(checkpoints.large_files(), 1);
        std::fs::write(root.join("small.txt"), "b").unwrap();
        std::fs::write(root.join("big.bin"), "changed").unwrap();
        let plan = checkpoints.plan(1).unwrap();
        assert_eq!(plan.files, [('M', "small.txt".to_owned())]);
        std::fs::remove_dir_all(base).unwrap();
    }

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
        let plan = checkpoints.plan(1).unwrap();
        assert_eq!(plan.keep, 3);
        assert_eq!(
            plan.files,
            [
                ('D', "gone.txt".to_owned()),
                ('M', "kept.txt".to_owned()),
                ('A', "new.txt".to_owned())
            ]
        );
        checkpoints.undo(1).unwrap();
        assert_eq!(
            std::fs::read_to_string(root.join("kept.txt")).unwrap(),
            "before"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("gone.txt")).unwrap(),
            "here"
        );
        assert!(!root.join("new.txt").exists());
        assert!(checkpoints.plan(1).is_none());
        std::fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn turns_list_newest_first_and_files_can_go_back_alone() {
        let base = std::env::temp_dir().join(format!("wick-undo-turns-{}", std::process::id()));
        let root = base.join("project");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "one").unwrap();
        let mut checkpoints = Checkpoints::new(base.join("shadow"), root.clone());
        checkpoints.begin_turn(0);
        checkpoints.before_change();
        std::fs::write(root.join("a.txt"), "two").unwrap();
        checkpoints.begin_turn(2);
        checkpoints.before_change();
        std::fs::write(root.join("b.txt"), "new").unwrap();
        let turns = checkpoints.turns();
        let summary: Vec<(usize, usize, Option<usize>)> = turns
            .iter()
            .map(|turn| (turn.turns, turn.keep, turn.files))
            .collect();
        assert_eq!(summary, [(1, 2, Some(1)), (2, 0, Some(2))]);
        assert!(turns.iter().all(|turn| turn.started.is_some()));
        let plan = checkpoints.restore_files(2).unwrap();
        assert_eq!(plan.files.len(), 2);
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "one");
        assert!(!root.join("b.txt").exists());
        assert_eq!(checkpoints.turns().len(), 2);
        checkpoints.forget(1);
        assert_eq!(checkpoints.turns().len(), 1);
        std::fs::remove_dir_all(base).unwrap();
    }
}
