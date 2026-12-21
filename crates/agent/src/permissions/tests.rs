use std::path::Path;

use serde_json::json;

use super::*;

fn rules(list: &[&str]) -> Vec<String> {
    list.iter().map(|rule| (*rule).to_owned()).collect()
}

fn ask_mode() -> Permissions {
    let deny: Vec<String> = DEFAULT_DENY.iter().map(|rule| (*rule).to_owned()).collect();
    Permissions::new(Mode::Ask, &rules(&["bash(cargo test*)"]), &[], &deny)
}

const ROOT: &str = "/work/app";

fn decide(permissions: &Permissions, tool: &str, arguments: &serde_json::Value) -> Decision {
    permissions.decide(tool, arguments, Path::new(ROOT))
}

#[test]
fn deny_beats_everything_even_yolo() {
    let mut permissions = ask_mode();
    permissions.mode = Mode::Yolo;
    assert!(matches!(
        decide(&permissions, "read", &json!({"path": "config/.env"})),
        Decision::Deny(_)
    ));
}

#[test]
fn read_only_commands_pass_and_chains_are_judged_by_parts() {
    let permissions = ask_mode();
    assert_eq!(
        decide(&permissions, "bash", &json!({"command": "git status -s"})),
        Decision::Allow
    );
    assert_eq!(
        decide(
            &permissions,
            "bash",
            &json!({"command": "cargo test && ls"})
        ),
        Decision::Allow
    );
    assert_eq!(
        decide(
            &permissions,
            "bash",
            &json!({"command": "ls && rm -rf dist"})
        ),
        Decision::Ask
    );
    assert_eq!(
        decide(&permissions, "bash", &json!({"command": "cat a > b"})),
        Decision::Ask
    );
    assert_eq!(
        decide(&permissions, "bash", &json!({"command": "find . -delete"})),
        Decision::Ask
    );
}

#[test]
fn modes_set_defaults_for_edits() {
    let mut permissions = ask_mode();
    let edit = json!({"path": "src/main.rs"});
    assert_eq!(decide(&permissions, "edit", &edit), Decision::Ask);
    permissions.mode = Mode::AutoEdit;
    assert_eq!(decide(&permissions, "edit", &edit), Decision::Allow);
    permissions.mode = Mode::Plan;
    assert!(matches!(
        decide(&permissions, "edit", &edit),
        Decision::Deny(_)
    ));
}

#[test]
fn writing_outside_the_project_asks_unless_yolo() {
    let mut permissions = ask_mode();
    assert_eq!(
        decide(&permissions, "write", &json!({"path": "/etc/hosts"})),
        Decision::Ask
    );
    permissions.mode = Mode::Yolo;
    assert_eq!(
        decide(&permissions, "write", &json!({"path": "/etc/hosts"})),
        Decision::Allow
    );
    permissions.mode = Mode::Ask;
    assert_eq!(
        decide(&permissions, "edit", &json!({"path": "../other/x"})),
        Decision::Ask
    );
    permissions.mode = Mode::AutoEdit;
    assert_eq!(
        decide(&permissions, "write", &json!({"path": "/work/app/x"})),
        Decision::Allow
    );
}

#[test]
fn always_remembers_the_command_prefix() {
    let mut permissions = ask_mode();
    permissions.allow_always(
        "bash",
        &json!({"command": "npm run build -- --watch"}),
        Path::new(ROOT),
        Source::Session,
    );
    assert_eq!(
        decide(&permissions, "bash", &json!({"command": "npm run lint"})),
        Decision::Allow
    );
    assert_eq!(
        decide(&permissions, "bash", &json!({"command": "npm install x"})),
        Decision::Ask
    );
}

#[test]
fn reading_several_files_is_denied_when_one_is_secret() {
    let permissions = ask_mode();
    let root = Path::new("/work/app");
    let arguments = json!({"paths": ["src/main.rs", ".env"]});
    assert!(matches!(
        permissions.decide("read", &arguments, root),
        Decision::Deny(_)
    ));
    let arguments = json!({"paths": ["src/main.rs", "README.md"]});
    assert_eq!(
        permissions.decide("read", &arguments, root),
        Decision::Allow
    );
}

#[test]
fn plan_mode_reads_and_runs_read_only_commands_but_never_asks() {
    let mut permissions = ask_mode();
    permissions.mode = Mode::Plan;
    let command = |text: &str| decide(&permissions, "bash", &json!({ "command": text }));
    assert_eq!(command("git log --oneline -5"), Decision::Allow);
    assert_eq!(
        command("find . -name '*.rs' 2>/dev/null | head -30"),
        Decision::Allow
    );
    assert!(matches!(command("cargo build"), Decision::Deny(_)));
    assert!(matches!(command("echo hi > notes.txt"), Decision::Deny(_)));
    assert!(matches!(
        decide(&permissions, "edit", &json!({"path": "src/main.rs"})),
        Decision::Deny(_)
    ));
    assert_eq!(
        decide(&permissions, "skill", &json!({"name": "review"})),
        Decision::Allow
    );
    let plan = json!({"items": [{"text": "read", "status": "doing"}]});
    assert_eq!(decide(&permissions, "plan", &plan), Decision::Allow);
    assert_eq!(decide(&ask_mode(), "plan", &plan), Decision::Allow);
}

#[test]
fn reading_commands_that_write_run_or_touch_secrets_are_asked() {
    let permissions = ask_mode();
    let command = |text: &str| decide(&permissions, "bash", &json!({ "command": text }));
    for asked in [
        "cat .env",
        "cat ~/.ssh/id_rsa",
        "head config/server.pem",
        "git branch -D feature",
        "git branch --delete feature",
        "rg --pre=./run.sh text",
        "git diff --output=patch.txt",
        "find . -name x -fprint out.txt",
    ] {
        assert_eq!(command(asked), Decision::Ask, "{asked}");
    }
    assert_eq!(command("git branch"), Decision::Allow);
    assert_eq!(command("cat .envrc.md"), Decision::Ask);
    assert_eq!(command("cat src/env.rs"), Decision::Allow);
}

#[test]
fn leaving_the_sandbox_asks_unless_yolo_and_plan_refuses_it() {
    let mut permissions = ask_mode();
    let command = |permissions: &Permissions, text: &str| {
        decide(
            permissions,
            "bash",
            &json!({ "command": text, "unsandboxed": true }),
        )
    };
    assert_eq!(command(&permissions, "ls"), Decision::Ask);
    assert_eq!(command(&permissions, "cargo test"), Decision::Ask);
    permissions.mode = Mode::Yolo;
    assert_eq!(command(&permissions, "curl example.com"), Decision::Allow);
    permissions.mode = Mode::Plan;
    assert!(matches!(command(&permissions, "ls"), Decision::Deny(_)));
    let mut denying = Permissions::new(Mode::Yolo, &[], &[], &rules(&["bash(git push*)"]));
    assert!(matches!(command(&denying, "git push"), Decision::Deny(_)));
    denying.allow_always(
        "bash",
        &json!({ "command": "git pull" }),
        Path::new(ROOT),
        Source::Session,
    );
    assert_eq!(command(&denying, "git pull"), Decision::Allow);
    denying.mode = Mode::Ask;
    assert_eq!(command(&denying, "git pull"), Decision::Ask);
}

#[test]
fn mcp_tools_ask_in_ask_mode_and_pass_in_yolo() {
    let mut permissions = ask_mode();
    let arguments = json!({"query": "x"});
    assert_eq!(
        decide(&permissions, "mcp__docs__search", &arguments),
        Decision::Ask
    );
    permissions.mode = Mode::AutoEdit;
    assert_eq!(
        decide(&permissions, "mcp__docs__search", &arguments),
        Decision::Ask
    );
    permissions.mode = Mode::Yolo;
    assert_eq!(
        decide(&permissions, "mcp__docs__search", &arguments),
        Decision::Allow
    );
}

#[test]
fn plan_mode_refuses_mcp_tools_unless_marked_read_only() {
    let mut permissions = Permissions::new(Mode::Plan, &[], &[], &[]);
    let arguments = json!({});
    assert!(matches!(
        decide(&permissions, "mcp__db__drop", &arguments),
        Decision::Deny(_)
    ));
    permissions.set_read_only_tools(["mcp__db__select".to_owned()]);
    assert_eq!(
        decide(&permissions, "mcp__db__select", &arguments),
        Decision::Ask
    );
    assert!(matches!(
        decide(&permissions, "mcp__db__drop", &arguments),
        Decision::Deny(_)
    ));
}

#[test]
fn mcp_rules_name_a_tool_a_server_or_a_pattern_of_arguments() {
    let permissions = Permissions::new(
        Mode::Ask,
        &rules(&[
            "mcp__docs",
            "mcp.github.get_issue",
            r#"mcp__github__search({"query":"repo:me/*})"#,
        ]),
        &[],
        &rules(&["mcp__shell__*"]),
    );
    let any = json!({"a": 1});
    assert_eq!(
        decide(&permissions, "mcp__docs__search", &any),
        Decision::Allow
    );
    assert_eq!(
        decide(&permissions, "mcp__docsearch__find", &any),
        Decision::Ask
    );
    assert_eq!(
        decide(&permissions, "mcp__github__get_issue", &any),
        Decision::Allow
    );
    assert_eq!(
        decide(
            &permissions,
            "mcp__github__search",
            &json!({"query": "repo:me/wick bug"})
        ),
        Decision::Allow
    );
    assert_eq!(
        decide(
            &permissions,
            "mcp__github__search",
            &json!({"query": "repo:other/x"})
        ),
        Decision::Ask
    );
    assert!(matches!(
        decide(&permissions, "mcp__shell__run", &any),
        Decision::Deny(_)
    ));
}

#[test]
fn saved_keys_are_never_read_and_commands_on_them_ask() {
    let permissions = ask_mode();
    for path in [
        "/home/me/.config/wick/auth.json",
        "/home/me/.codex/auth.json",
        "/home/me/.claude/.credentials.json",
    ] {
        assert!(
            matches!(
                decide(&permissions, "read", &json!({"path": path})),
                Decision::Deny(_)
            ),
            "{path}"
        );
        assert_eq!(
            decide(
                &permissions,
                "bash",
                &json!({"command": format!("cat {path}")})
            ),
            Decision::Ask
        );
    }
}

#[test]
fn generating_media_is_a_write() {
    for tool in ["image_generate", "video_generate"] {
        let mut permissions = ask_mode();
        let media = json!({"prompt": "a fox", "path": "art/fox"});
        assert_eq!(decide(&permissions, tool, &media), Decision::Ask);
        permissions.mode = Mode::AutoEdit;
        assert_eq!(decide(&permissions, tool, &media), Decision::Allow);
        let outside = json!({"prompt": "a fox", "path": "../fox"});
        assert_eq!(decide(&permissions, tool, &outside), Decision::Ask);
        permissions.mode = Mode::Yolo;
        assert_eq!(decide(&permissions, tool, &media), Decision::Allow);
        permissions.mode = Mode::Plan;
        assert!(matches!(
            decide(&permissions, tool, &media),
            Decision::Deny(_)
        ));
    }
}

#[test]
fn web_calls_ask_per_domain_and_always_remembers_the_host() {
    let mut permissions = ask_mode();
    let fetch = |permissions: &Permissions, url: &str| {
        decide(permissions, "web_fetch", &json!({ "url": url }))
    };
    assert_eq!(fetch(&permissions, "https://docs.rs/ureq"), Decision::Ask);
    permissions.allow_always(
        "web_fetch",
        &json!({ "url": "https://Docs.rs/serde" }),
        Path::new(ROOT),
        Source::Session,
    );
    assert_eq!(
        fetch(&permissions, "https://docs.rs:443/ureq?x=1"),
        Decision::Allow
    );
    assert_eq!(
        fetch(&permissions, "https://user@docs.rs/ureq"),
        Decision::Allow
    );
    assert_eq!(
        fetch(&permissions, "https://docs.rs.evil.example/"),
        Decision::Ask
    );
    let search = json!({ "query": "rust" });
    assert_eq!(decide(&permissions, "web_search", &search), Decision::Ask);
    permissions.allow_always("web_search", &search, Path::new(ROOT), Source::Session);
    assert_eq!(
        decide(&permissions, "web_search", &json!({ "query": "other" })),
        Decision::Allow
    );
    permissions.mode = Mode::Plan;
    assert_eq!(fetch(&permissions, "https://example.com/"), Decision::Ask);
    permissions.mode = Mode::Yolo;
    assert_eq!(fetch(&permissions, "https://example.com/"), Decision::Allow);
}

#[test]
fn domain_rules_allow_and_deny_hosts_and_subdomains() {
    let permissions = Permissions::new(
        Mode::Ask,
        &rules(&[
            "web_fetch(domain:*.rust-lang.org)",
            "web_fetch(domain:github.com)",
        ]),
        &[],
        &rules(&["web_fetch(domain:evil.example)"]),
    );
    let fetch = |url: &str| decide(&permissions, "web_fetch", &json!({ "url": url }));
    assert_eq!(fetch("https://doc.rust-lang.org/std/"), Decision::Allow);
    assert_eq!(fetch("https://rust-lang.org/"), Decision::Allow);
    assert_eq!(fetch("https://github.com/a/b"), Decision::Allow);
    assert_eq!(fetch("https://gist.github.com/a"), Decision::Ask);
    assert!(matches!(fetch("http://evil.example/x"), Decision::Deny(_)));
}

#[test]
fn an_active_skill_allows_its_tools_until_the_turn_ends() {
    let mut permissions = ask_mode();
    permissions.set_skill_rules([(
        "release".to_owned(),
        rules(&["bash(git tag*)", "edit(CHANGELOG.md)", "read(**)"]),
    )]);
    let tag = json!({"command": "git tag v1"});
    let changelog = json!({"path": "CHANGELOG.md"});
    assert_eq!(decide(&permissions, "bash", &tag), Decision::Ask);
    permissions.activate_skill("release");
    assert_eq!(decide(&permissions, "bash", &tag), Decision::Allow);
    assert_eq!(decide(&permissions, "edit", &changelog), Decision::Allow);
    assert_eq!(
        decide(
            &permissions,
            "bash",
            &json!({"command": "git tag v1 && rm -rf x"})
        ),
        Decision::Ask
    );
    assert_eq!(
        decide(&permissions, "edit", &json!({"path": "/etc/hosts"})),
        Decision::Ask
    );
    assert_eq!(
        decide(
            &permissions,
            "bash",
            &json!({"command": "git tag v1", "unsandboxed": true})
        ),
        Decision::Ask
    );
    assert!(matches!(
        decide(&permissions, "read", &json!({"path": ".env"})),
        Decision::Deny(_)
    ));
    permissions.end_skills();
    assert_eq!(decide(&permissions, "bash", &tag), Decision::Ask);
}

#[test]
fn an_active_skill_never_widens_plan_mode() {
    let mut permissions = Permissions::new(Mode::Plan, &[], &[], &[]);
    permissions.set_skill_rules([("fix".to_owned(), rules(&["edit", "bash(make*)"]))]);
    permissions.activate_skill("fix");
    assert!(matches!(
        decide(&permissions, "edit", &json!({"path": "src/main.rs"})),
        Decision::Deny(_)
    ));
    assert!(matches!(
        decide(&permissions, "bash", &json!({"command": "make"})),
        Decision::Deny(_)
    ));
}

#[test]
fn background_jobs_are_read_and_stopped_without_asking_but_never_started_early() {
    let permissions = ask_mode();
    assert_eq!(
        decide(&permissions, "bash_output", &json!({"id": "job1"})),
        Decision::Allow
    );
    assert_eq!(
        decide(&permissions, "bash_kill", &json!({"id": "job1"})),
        Decision::Allow
    );
    assert!(permissions.reads_only("bash_output", &json!({"id": "job1"})));
    assert!(!permissions.reads_only(
        "bash",
        &json!({"command": "tail -f log", "run_in_background": true})
    ));
}

#[cfg(unix)]
#[test]
fn writes_inside_an_added_folder_follow_the_mode() {
    let mut permissions = Permissions::new(Mode::AutoEdit, &[], &[], &[]);
    let root = Path::new("/work/app");
    let inside = json!({"path": "/work/shared/notes.md", "content": ""});
    let escaping = json!({"path": "/work/shared/../secret.md", "content": ""});
    assert_eq!(permissions.decide("write", &inside, root), Decision::Ask);
    permissions.add_directory(std::path::PathBuf::from("/work/shared"));
    permissions.add_directory(std::path::PathBuf::from("/work/shared"));
    assert_eq!(permissions.added_directories().len(), 1);
    assert_eq!(permissions.decide("write", &inside, root), Decision::Allow);
    assert_eq!(permissions.decide("write", &escaping, root), Decision::Ask);
}
