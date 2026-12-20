use std::sync::Arc;

use serde_json::json;

use super::*;

fn write_skill(folder: &Path, name: &str, header: &str, body: &str) {
    let directory = folder.join(name);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(
        directory.join("SKILL.md"),
        format!("---\n{header}\n---\n{body}\n"),
    )
    .unwrap();
}

fn context_with(skills: Skills, root: &Path) -> ToolContext {
    ToolContext::new(root.to_path_buf(), root.join(".spill")).with_skills(Arc::new(skills))
}

#[test]
fn project_skills_win_and_problems_are_reported() {
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().join("project/.agents/skills");
    let user = directory.path().join("home/.agents/skills");
    write_skill(
        &project,
        "review",
        "name: review\ndescription: Project review",
        "p",
    );
    write_skill(
        &user,
        "review",
        "name: review\ndescription: User review",
        "u",
    );
    write_skill(
        &user,
        "deploy",
        "name: Deploy_It\ndescription: Ship it",
        "d",
    );
    write_skill(&user, "empty", "name: empty", "nothing");
    std::fs::create_dir_all(user.join("notes")).unwrap();
    std::fs::write(user.join("README.md"), "not a skill").unwrap();
    let skills = Skills::discover(&[(project, Scope::Project), (user, Scope::User)]);
    let names: Vec<_> = skills
        .list
        .iter()
        .map(|skill| skill.name.as_str())
        .collect();
    assert_eq!(names, ["Deploy_It", "review"]);
    assert_eq!(skills.find("review").unwrap().description, "Project review");
    assert_eq!(skills.find("review").unwrap().scope, Scope::Project);
    let warnings = skills.warnings.join("\n");
    assert!(warnings.contains("is hidden by"), "{warnings}");
    assert!(
        warnings.contains("differs from its folder deploy"),
        "{warnings}"
    );
    assert!(
        warnings.contains("empty/SKILL.md skipped: no description"),
        "{warnings}"
    );
}

#[cfg(unix)]
#[test]
fn the_same_folder_through_a_link_counts_once() {
    let directory = tempfile::tempdir().unwrap();
    let real = directory.path().join("agents");
    let linked = directory.path().join("claude");
    write_skill(&real, "lint", "description: Lint the code", "body");
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    let skills = Skills::discover(&[(real, Scope::User), (linked, Scope::User)]);
    assert_eq!(skills.list.len(), 1);
    assert_eq!(skills.list[0].name, "lint");
    assert!(skills.warnings.is_empty(), "{:?}", skills.warnings);
}

#[test]
fn catalog_lists_one_line_per_skill_and_leaves_out_user_only_ones() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().to_path_buf();
    let long = "word ".repeat(100);
    write_skill(&folder, "alpha", &format!("description: >\n  {long}"), "a");
    write_skill(
        &folder,
        "deploy",
        "description: Deploy\ndisable-model-invocation: true",
        "d",
    );
    let skills = Skills::discover(&[(folder, Scope::User)]);
    let catalog = skills.catalog();
    let line = catalog
        .lines()
        .find(|line| line.starts_with("- alpha"))
        .unwrap();
    assert!(line.ends_with('…') && line.chars().count() < 270, "{line}");
    assert!(!catalog.contains("deploy"));
    let spec = skills.spec().unwrap();
    assert_eq!(
        spec.parameters["properties"]["name"]["enum"],
        json!(["alpha"])
    );
    assert!(Skills::default().catalog().is_empty() && Skills::default().spec().is_none());
}

#[test]
fn tool_returns_body_folder_and_files_but_not_their_text() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().join("skills");
    write_skill(
        &folder,
        "pdf",
        "name: pdf\ndescription: PDFs",
        "Run scripts/extract.py from ${CLAUDE_SKILL_DIR}.",
    );
    let skill_folder = folder.join("pdf");
    std::fs::create_dir_all(skill_folder.join("scripts")).unwrap();
    std::fs::write(skill_folder.join("scripts/extract.py"), "secret source").unwrap();
    let skills = Skills::discover(&[(folder, Scope::Project)]);
    let context = context_with(skills, directory.path());
    let output = crate::run("skill", &json!({"name": "pdf"}), &context);
    assert!(!output.is_error, "{}", output.text);
    assert!(
        output
            .text
            .starts_with("<skill_content name=\"pdf\">\nRun scripts/extract.py from ")
    );
    assert!(
        output
            .text
            .contains(&format!("Skill folder: {}", crate::slashed(&skill_folder)))
    );
    assert!(output.text.contains("- scripts/extract.py"));
    assert!(!output.text.contains("secret source") && !output.text.contains("description"));
    let missing = crate::run("skill", &json!({"name": "nope"}), &context);
    assert!(missing.is_error && missing.text.contains("available: pdf"));
}

#[test]
fn user_only_skills_are_refused_to_the_model_and_started_by_slash() {
    let directory = tempfile::tempdir().unwrap();
    let folder = directory.path().to_path_buf();
    write_skill(
        &folder,
        "deploy",
        "description: Deploy\ndisable-model-invocation: true",
        "Deploy to $ARGUMENTS now.",
    );
    write_skill(&folder, "plain", "description: Plain", "No placeholder.");
    write_skill(
        &folder,
        "quiet",
        "description: Quiet\nuser-invocable: false",
        "q",
    );
    let skills = Skills::discover(&[(folder, Scope::User)]);
    let context = context_with(skills.clone(), directory.path());
    let refused = crate::run("skill", &json!({"name": "deploy"}), &context);
    assert!(refused.is_error && refused.text.contains("/deploy"));
    let note = skills.user_note("/deploy staging").unwrap().unwrap();
    assert!(note.starts_with("[wick: the user started the skill deploy"));
    assert!(note.contains("Deploy to staging now.") && note.ends_with("\n\n"));
    let appended = skills.user_note("/plain a b").unwrap().unwrap();
    assert!(appended.contains("No placeholder.\n\nARGUMENTS: a b"));
    assert!(skills.user_note("/quiet").is_none());
    assert!(skills.user_note("/help").is_none());
}

#[test]
fn reads_allowed_tools_as_permission_rules() {
    let directory = tempfile::tempdir().unwrap();
    write_skill(
        directory.path(),
        "release",
        "description: Cut a release\nallowed-tools: Bash(git tag:*), Read\nuser-invocable: true",
        "Tag it",
    );
    let skills = Skills::discover(&[(directory.path().to_path_buf(), Scope::User)]);
    let release = skills.started_by("/release v2").unwrap();
    assert_eq!(release.allowed_tools, ["bash(git tag*)", "read"]);
    assert_eq!(
        skills.allowed_tools().collect::<Vec<_>>(),
        [(
            "release".to_owned(),
            vec!["bash(git tag*)".to_owned(), "read".to_owned()]
        )]
    );
    assert!(skills.started_by("/nothing").is_none());
}

#[test]
fn commands_are_user_skills_named_by_their_subfolder() {
    let directory = tempfile::tempdir().unwrap();
    let commands = directory.path().join("commands");
    let prompts = directory.path().join("prompts");
    std::fs::create_dir_all(commands.join("git")).unwrap();
    std::fs::create_dir_all(&prompts).unwrap();
    std::fs::write(
        commands.join("git/push.md"),
        "---\nargument-hint: [remote] [branch]\nallowed-tools: Bash(git push:*)\n---\n\
         Push $2 to $1. All: $ARGUMENTS",
    )
    .unwrap();
    std::fs::write(
        commands.join("review.md"),
        "---\ndescription: Review the diff\n---\nReview it.",
    )
    .unwrap();
    std::fs::write(prompts.join("review.md"), "# Codex review\nOther text").unwrap();
    std::fs::write(prompts.join("explain.md"), "# Explain the code\nExplain").unwrap();
    std::fs::write(prompts.join("notes.txt"), "not a prompt").unwrap();
    let mut skills = Skills::default();
    skills.add_commands(&[(commands, Scope::Project), (prompts, Scope::User)]);
    let names: Vec<_> = skills
        .list
        .iter()
        .map(|skill| skill.name.as_str())
        .collect();
    assert_eq!(names, ["explain", "git:push", "review"]);
    let push = skills.find("git:push").unwrap();
    assert_eq!(push.kind, Kind::Command);
    assert_eq!(push.argument_hint.as_deref(), Some("[remote] [branch]"));
    assert_eq!(push.allowed_tools, ["bash(git push*)"]);
    assert!(!push.model_invocable && push.user_invocable);
    assert!(skills.find("review").unwrap().model_invocable);
    assert_eq!(
        skills.find("explain").unwrap().description,
        "Explain the code"
    );
    assert!(
        skills.warnings[0].contains("is hidden by"),
        "{:?}",
        skills.warnings
    );
    let note = skills.user_note("/git:push origin main").unwrap().unwrap();
    assert!(
        note.contains("Push main to origin. All: origin main"),
        "{note}"
    );
    assert!(!note.contains("Skill folder"), "{note}");
    assert_eq!(
        skills.spec().unwrap().parameters["properties"]["name"]["enum"],
        json!(["review"])
    );
}

#[test]
fn a_skill_wins_over_a_command_of_the_same_name() {
    let directory = tempfile::tempdir().unwrap();
    let skills_folder = directory.path().join("skills");
    let commands = directory.path().join("commands");
    write_skill(&skills_folder, "lint", "description: Lint skill", "s");
    std::fs::create_dir_all(&commands).unwrap();
    std::fs::write(commands.join("lint.md"), "Lint command").unwrap();
    let mut skills = Skills::discover(&[(skills_folder, Scope::User)]);
    skills.add_commands(&[(commands, Scope::User)]);
    assert_eq!(skills.list.len(), 1);
    assert_eq!(skills.list[0].kind, Kind::Skill);
}
