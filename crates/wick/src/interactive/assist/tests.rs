use super::*;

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
