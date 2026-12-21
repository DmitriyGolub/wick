use super::*;

const REVIEW: &str = "---
description: Review the change from two sides
---

A note for people, not a step.

# Review
Read `git diff HEAD` first.

## Security
Look for injection in $ARGUMENTS.

## Tests
Check the tests.
```
# not a stage
```

# Report
Merge the findings above.
";

#[test]
fn stages_run_in_order_and_their_steps_share_the_stage_text() {
    let (description, rest) = front_matter(REVIEW);
    assert_eq!(description, "Review the change from two sides");
    let stages = stages(rest);
    assert_eq!(stages.len(), 2);
    assert_eq!(stages[0].title, "Review");
    let names: Vec<&str> = stages[0]
        .steps
        .iter()
        .map(|step| step.name.as_str())
        .collect();
    assert_eq!(names, ["Security", "Tests"]);
    assert_eq!(
        stages[0].steps[0].prompt,
        "Read `git diff HEAD` first.\n\nLook for injection in $ARGUMENTS."
    );
    assert!(
        stages[0].steps[1]
            .prompt
            .ends_with("```\n# not a stage\n```")
    );
    assert_eq!(stages[1].steps.len(), 1);
    assert_eq!(stages[1].steps[0].name, "Report");
    assert_eq!(stages[1].steps[0].prompt, "Merge the findings above.");
}

#[test]
fn steps_without_a_stage_form_one_stage_and_take_the_arguments() {
    let stages = stages("## One\nfirst $ARGUMENTS\n## Two\nsecond\n## Empty\n");
    assert_eq!(stages.len(), 1);
    assert_eq!(stages[0].steps.len(), 2);
    assert_eq!(stages[0].steps[0].task("src/"), "first src/");
    assert_eq!(stages[0].steps[1].task("src/"), "second\n\nInput: src/");
    assert_eq!(stages[0].steps[1].task(""), "second");
}

#[test]
fn project_workflows_need_trust_and_scripts_keep_their_meta() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("app");
    let user = base.path().join("user");
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::create_dir_all(root.join(".wick/workflows")).unwrap();
    std::fs::create_dir_all(root.join(".claude/workflows")).unwrap();
    std::fs::create_dir_all(&user).unwrap();
    std::fs::write(root.join(".wick/workflows/review.md"), REVIEW).unwrap();
    std::fs::write(
        root.join(".claude/workflows/audit.js"),
        "export const meta = {\n  name: 'audit-routes',\n  description: \"Audit routes\",\n}\n",
    )
    .unwrap();
    std::fs::write(user.join("review.md"), "# Other\ntext\n").unwrap();
    std::fs::write(user.join("blank.md"), "just words\n").unwrap();
    let (trusted, notes) = discover(&root, std::slice::from_ref(&user), true);
    let names: Vec<&str> = trusted
        .iter()
        .map(|workflow| workflow.name.as_str())
        .collect();
    assert_eq!(names, ["audit-routes", "review"]);
    assert_eq!(trusted[0].description, "Audit routes");
    assert!(matches!(trusted[0].body, Body::Script(_)));
    assert_eq!(trusted[1].path, root.join(".wick/workflows/review.md"));
    assert!(notes[0].contains("no # stage"));
    let (untrusted, notes) = discover(&root, std::slice::from_ref(&user), false);
    assert_eq!(untrusted.len(), 1);
    assert_eq!(untrusted[0].path, user.join("review.md"));
    assert!(notes[0].contains("not trusted"));
}
