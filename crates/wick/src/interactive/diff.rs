//! `/diff`: the files this conversation changed, from the `/undo` snapshots, or the uncommitted
//! changes git sees before there are any; a long patch comes in pages that fit the screen.

use std::fmt::Write;
use std::path::Path;

use super::Interface;
use crate::style::Color;

/// Lines kept free around a page for the input, the footer and the page's own notes.
const ROOM_AROUND_PAGE: usize = 8;
const SMALLEST_PAGE: usize = 10;

/// `/diff` shows the first page, `/diff N` page N.
pub fn show(interface: &mut Interface, page: Option<&str>) {
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let root = session.agent.root.clone();
    let (title, patch) = if let Some(patch) = session.checkpoints.session_diff() {
        ("changes in this conversation", patch)
    } else if let Some(patch) = git_changes(&root) {
        (
            "nothing changed by wick yet; uncommitted changes in git",
            patch,
        )
    } else {
        interface.say("no changes in this conversation, and this folder is not in git");
        return;
    };
    if patch.trim().is_empty() {
        interface.say(&format!("{title}: none"));
        return;
    }
    let lines: Vec<&str> = patch.lines().collect();
    let height = super::screen::terminal_height()
        .saturating_sub(ROOM_AROUND_PAGE)
        .max(SMALLEST_PAGE);
    let wanted = page.and_then(|page| page.parse().ok()).unwrap_or(1);
    let (number, pages, shown) = page_of(&lines, height, wanted);
    if pages > 1 {
        interface.say(&format!("{title} · page {number} of {pages}"));
    } else {
        interface.say(title);
    }
    for line in shown {
        let painted = interface.painter.paint(line_color(line), line);
        interface.finished.push(format!("  {painted}"));
    }
    if number < pages {
        interface.say(&format!("/diff {} shows the next page", number + 1));
    }
    interface.finished.push(String::new());
}

/// Page `wanted` of `lines`, kept in range, with its number and the count of pages.
fn page_of<'lines>(
    lines: &'lines [&'lines str],
    height: usize,
    wanted: usize,
) -> (usize, usize, &'lines [&'lines str]) {
    let pages = lines.len().div_ceil(height).max(1);
    let number = wanted.clamp(1, pages);
    let start = (number - 1) * height;
    let end = (start + height).min(lines.len());
    (number, pages, &lines[start..end])
}

fn line_color(line: &str) -> Color {
    if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ") {
        Color::Leaf
    } else if line.starts_with('+') {
        Color::Added
    } else if line.starts_with('-') {
        Color::Removed
    } else if line.starts_with("@@") {
        Color::Amber
    } else {
        Color::Dim
    }
}

/// `git diff HEAD` and the names of new files git does not track yet; nothing outside git.
fn git_changes(root: &Path) -> Option<String> {
    let mut patch = git(root, &["diff", "HEAD", "--no-color", "--no-ext-diff"])
        .or_else(|| git(root, &["diff", "--no-color", "--no-ext-diff"]))?;
    let untracked = git(root, &["ls-files", "--others", "--exclude-standard"]).unwrap_or_default();
    for path in untracked.lines() {
        if !patch.is_empty() {
            patch.push('\n');
        }
        let _ = write!(patch, "+++ new file, not in git yet: {path}");
    }
    Some(patch)
}

/// What `git` printed, or nothing when it failed or is not there.
pub fn git(root: &Path, arguments: &[&str]) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(["-c", "core.quotepath=false"])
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_stay_in_range() {
        let lines: Vec<&str> = (0..25).map(|_| "x").collect();
        assert_eq!(page_of(&lines, 10, 1).0..=page_of(&lines, 10, 1).1, 1..=3);
        assert_eq!(page_of(&lines, 10, 3).2.len(), 5);
        assert_eq!(page_of(&lines, 10, 9).0, 3);
        assert_eq!(page_of(&lines, 10, 0).0, 1);
        assert_eq!(page_of(&[], 10, 1), (1, 1, &[][..]));
    }

    #[test]
    fn colors_follow_the_patch() {
        assert_eq!(line_color("+added"), Color::Added);
        assert_eq!(line_color("-removed"), Color::Removed);
        assert_eq!(line_color("--- a/file"), Color::Leaf);
        assert_eq!(line_color("@@ -1 +1 @@"), Color::Amber);
        assert_eq!(line_color(" context"), Color::Dim);
    }

    #[test]
    fn git_changes_list_new_files_too() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(git_changes(folder.path()), None);
        git(folder.path(), &["init", "-q"]).unwrap();
        std::fs::write(folder.path().join("new.txt"), "fresh").unwrap();
        let patch = git_changes(folder.path()).unwrap();
        assert!(patch.contains("not in git yet: new.txt"));
    }
}
