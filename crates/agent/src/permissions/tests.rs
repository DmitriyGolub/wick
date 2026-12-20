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
fn writing_outside_the_project_always_asks() {
    let mut permissions = ask_mode();
    permissions.mode = Mode::Yolo;
    assert_eq!(
        decide(&permissions, "write", &json!({"path": "/etc/hosts"})),
        Decision::Ask
    );
    assert_eq!(
        decide(&permissions, "edit", &json!({"path": "../other/x"})),
        Decision::Ask
    );
    assert_eq!(
        decide(&permissions, "write", &json!({"path": "/work/app/x"})),
        Decision::Allow
    );
}

#[test]
fn always_remembers_the_command_prefix() {
    let mut permissions = ask_mode();
    permissions.allow_always("bash", &json!({"command": "npm run build -- --watch"}));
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
fn leaving_the_sandbox_always_asks_and_plan_refuses_it() {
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
    assert_eq!(command(&permissions, "curl example.com"), Decision::Ask);
    permissions.mode = Mode::Plan;
    assert!(matches!(command(&permissions, "ls"), Decision::Deny(_)));
    let mut denying = Permissions::new(Mode::Yolo, &[], &[], &rules(&["bash(git push*)"]));
    assert!(matches!(command(&denying, "git push"), Decision::Deny(_)));
    denying.allow_always("bash", &json!({ "command": "git pull" }));
    assert_eq!(command(&denying, "git pull"), Decision::Ask);
}
