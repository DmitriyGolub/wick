use super::*;

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// The project rules alone, without a home folder.
fn project_rules(root: &Path) -> String {
    rules(root, &RuleSources::default())
}

#[test]
fn rules_gather_from_the_repository_root_down_and_override_wins() {
    let base = folder();
    let base = base.path();
    let inner = base.join("crates/app");
    std::fs::create_dir_all(base.join(".git")).unwrap();
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::write(base.join("AGENTS.md"), "use tabs").unwrap();
    std::fs::write(inner.join("AGENTS.md"), "app rules").unwrap();
    std::fs::write(inner.join("AGENTS.override.md"), "override rules").unwrap();
    assert_eq!(
        project_rules(&inner),
        "# AGENTS.md\n\nuse tabs\n\n# crates/app/AGENTS.override.md\n\noverride rules"
    );
    assert_eq!(project_rules(base), "use tabs");
}

#[test]
fn user_rules_come_first_and_missing_files_are_skipped() {
    let base = folder();
    let home = base.path().join("home");
    let project = base.path().join("project");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::fs::write(home.join(".claude/CLAUDE.md"), "answer briefly").unwrap();
    std::fs::write(project.join("AGENTS.md"), "use tabs").unwrap();
    let sources = RuleSources {
        user_files: vec![
            home.join(".codex/AGENTS.md"),
            home.join(".claude/CLAUDE.md"),
        ],
        home: Some(home.clone()),
    };
    assert_eq!(
        rules(&project, &sources),
        "# ~/.claude/CLAUDE.md\n\nanswer briefly\n\n# AGENTS.md\n\nuse tabs"
    );
}

#[test]
fn imports_follow_at_paths_inside_the_project_and_home_only() {
    let base = folder();
    let home = base.path().join("home");
    let project = base.path().join("project");
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::fs::create_dir_all(project.join("docs")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(
        project.join("AGENTS.md"),
        "See @docs/style.md, and @~/mine.md.\n`@docs/skip.md` and @../outside.md\n```\n@docs/skip.md\n```\nmail me@example.com @.env",
    )
    .unwrap();
    std::fs::write(project.join("docs/style.md"), "short names; @deep.md").unwrap();
    std::fs::write(project.join("docs/deep.md"), "deep rule").unwrap();
    std::fs::write(project.join("docs/skip.md"), "skipped").unwrap();
    std::fs::write(home.join("mine.md"), "my rule").unwrap();
    std::fs::write(project.join(".env"), "TOKEN=secret").unwrap();
    std::fs::write(base.path().join("outside.md"), "outside").unwrap();
    let sources = RuleSources {
        user_files: Vec::new(),
        home: Some(home),
    };
    let text = rules(&project, &sources);
    assert!(text.contains("# docs/style.md\n\nshort names"));
    assert!(text.contains("# docs/deep.md\n\ndeep rule"));
    assert!(text.contains("# ~/mine.md\n\nmy rule"));
    assert!(!text.contains("skipped") && !text.contains("\noutside"));
    assert!(!text.contains("TOKEN"));
    let files: Vec<(String, bool)> = rule_files(&project, &sources)
        .into_iter()
        .map(|file| (file.shown, file.imported))
        .collect();
    assert_eq!(
        files,
        [
            ("AGENTS.md".to_owned(), false),
            ("docs/style.md".to_owned(), true),
            ("docs/deep.md".to_owned(), true),
            ("~/mine.md".to_owned(), true),
        ]
    );
}

#[test]
fn imports_stop_at_the_depth_limit_and_never_loop() {
    let base = folder();
    let project = base.path();
    std::fs::create_dir_all(project.join(".git")).unwrap();
    std::fs::write(project.join("AGENTS.md"), "root @one.md").unwrap();
    std::fs::write(project.join("one.md"), "one @two.md @AGENTS.md").unwrap();
    std::fs::write(project.join("two.md"), "two @three.md").unwrap();
    std::fs::write(project.join("three.md"), "three @four.md").unwrap();
    std::fs::write(project.join("four.md"), "four").unwrap();
    let text = project_rules(project);
    assert!(text.contains("three @four.md"));
    assert!(!text.contains("# four.md"));
    assert_eq!(text.matches("root @one.md").count(), 1);
}

#[test]
fn reads_import_words_outside_code() {
    assert_eq!(
        imported_paths("@a.md and @b/c (@x) `@d.md`\n```\n@e.md\n```\n@f.md."),
        ["a.md", "b/c", "f.md"]
    );
}
