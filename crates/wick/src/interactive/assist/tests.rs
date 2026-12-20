use super::*;

fn git_in(root: &Path, arguments: &[&str]) {
    let status = std::process::Command::new("git")
        .args(["-c", "user.email=wick@example.com", "-c", "user.name=wick"])
        .args(arguments)
        .current_dir(root)
        .output()
        .unwrap()
        .status;
    assert!(status.success(), "git {arguments:?}");
}

#[test]
fn init_creates_or_updates_agents_md() {
    let folder = tempfile::tempdir().unwrap();
    let fresh = init_prompt(folder.path());
    assert!(fresh.contains(NEW_FILE) && !fresh.contains("{existing}"));
    std::fs::write(folder.path().join("AGENTS.md"), "rules").unwrap();
    std::fs::write(folder.path().join("CLAUDE.md"), "more").unwrap();
    let update = init_prompt(folder.path());
    assert!(update.contains(EXISTING_FILE) && update.contains(OTHER_RULES));
    assert!(update.starts_with("[wick: /init.") && update.ends_with(']'));
}

#[test]
fn review_needs_changes_or_a_known_branch() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path();
    assert!(review_target(root, None).unwrap_err().contains("not a git"));
    git_in(root, &["init", "-q", "-b", "main"]);
    std::fs::write(root.join("a.txt"), "one").unwrap();
    git_in(root, &["add", "."]);
    git_in(root, &["commit", "-qm", "first"]);
    assert!(
        review_target(root, None)
            .unwrap_err()
            .contains("no uncommitted")
    );
    std::fs::write(root.join("a.txt"), "two").unwrap();
    assert_eq!(review_target(root, None).unwrap(), UNCOMMITTED);
    let against = review_target(root, Some("main")).unwrap();
    assert!(against.contains("against 'main'") && against.contains("git diff "));
    assert!(review_target(root, Some("nowhere")).is_err());
}
