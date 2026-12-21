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

#[test]
fn redo_puts_back_an_undone_turn_unless_files_changed_since() {
    let base = std::env::temp_dir().join(format!("wick-undo-redo-{}", std::process::id()));
    let root = base.join("project");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.txt"), "one").unwrap();
    let mut checkpoints = Checkpoints::new(base.join("shadow"), root.clone());
    checkpoints.begin_turn(0);
    checkpoints.before_change();
    std::fs::write(root.join("a.txt"), "two").unwrap();
    std::fs::write(root.join("b.txt"), "new").unwrap();
    let (plan, undone) = checkpoints.undo_keeping(1).unwrap();
    assert_eq!(plan.files.len(), 2);
    assert!(checkpoints.plan(1).is_none());
    std::fs::write(root.join("a.txt"), "mine").unwrap();
    let error = checkpoints.redo(&undone).unwrap_err();
    assert!(error.contains("changed"), "{error}");
    std::fs::write(root.join("a.txt"), "one").unwrap();
    assert_eq!(checkpoints.redo(&undone).unwrap().len(), 2);
    assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "two");
    assert_eq!(std::fs::read_to_string(root.join("b.txt")).unwrap(), "new");
    assert_eq!(checkpoints.plan(1).unwrap().keep, 0);
    std::fs::remove_dir_all(base).unwrap();
}
