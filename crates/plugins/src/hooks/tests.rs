#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use serde_json::json;

use super::settings::read_file;
use super::*;

fn script(directory: &Path, name: &str, body: &str) -> String {
    let path = directory.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

fn runner(event: &str, matcher: &str, command: &str, extra: &str) -> HookRunner {
    let toml_text = format!(
        "[[{event}]]\nmatcher = \"{matcher}\"\n[[{event}.hooks]]\ntype = \"command\"\ncommand = \"{command}\"\n{extra}"
    );
    let settings: HookSettings = toml_from(&toml_text);
    HookRunner::new(&[settings], Arc::default()).unwrap()
}

fn toml_from(text: &str) -> HookSettings {
    toml::from_str(text).unwrap()
}

fn session(directory: &Path) -> HookSession<'_> {
    HookSession {
        session_id: "s1",
        transcript_path: None,
        cwd: directory,
        permission_mode: "default",
    }
}

fn bash_call(input: &Value) -> HookEvent<'_> {
    HookEvent::PreToolUse {
        tool: "bash",
        call_id: "c1",
        input,
    }
}

#[test]
fn matchers_follow_claude_code() {
    let names = ["Bash", "bash"];
    assert!(Matcher::parse("").unwrap().matches(&names));
    assert!(Matcher::parse("*").unwrap().matches(&names));
    assert!(Matcher::parse("Edit|Bash").unwrap().matches(&names));
    assert!(Matcher::parse("bash").unwrap().matches(&names));
    assert!(!Matcher::parse("Bas").unwrap().matches(&names));
    assert!(Matcher::parse("^B.*").unwrap().matches(&names));
    assert!(
        Matcher::parse("Notebook.*")
            .unwrap()
            .matches(&["NotebookEdit"])
    );
    assert!(Matcher::parse("(").is_err());
}

#[test]
fn tool_inputs_take_claude_code_names_and_come_back() {
    let root = Path::new("/work");
    let edit = json!({"path": "a.rs", "old": "x", "new": "y", "all": true});
    let seen = names::claude_inputs("edit", &edit, root);
    assert_eq!(
        seen,
        [
            json!({"file_path": "/work/a.rs", "old_string": "x", "new_string": "y", "replace_all": true})
        ]
    );
    assert_eq!(
        names::wick_input("edit", &seen[0]),
        json!({"path": "/work/a.rs", "old": "x", "new": "y", "all": true})
    );
    let bash = json!({"command": "ls", "timeout": 5});
    let seen = names::claude_inputs("bash", &bash, root);
    assert_eq!(seen, [json!({"command": "ls", "timeout": 5000})]);
    assert_eq!(names::wick_input("bash", &seen[0]), bash);
    let read = json!({"paths": ["a", "/b"]});
    assert_eq!(
        names::claude_inputs("read", &read, root),
        [json!({"file_path": "/work/a"}), json!({"file_path": "/b"})]
    );
    let fetch = json!({"url": "https://a.example", "query": "cache"});
    assert_eq!(names::claude_name("web_fetch"), "WebFetch");
    assert_eq!(
        names::claude_inputs("web_fetch", &fetch, root),
        [json!({"url": "https://a.example", "prompt": "cache"})]
    );
}

#[test]
fn exit_two_blocks_with_stderr_and_stdin_has_the_event() {
    let directory = tempfile::tempdir().unwrap();
    let seen = directory.path().join("seen.json");
    let guard = script(
        directory.path(),
        "guard.sh",
        &format!(
            "cat > {}\necho \"$CLAUDE_PROJECT_DIR\" > {}.dir\necho 'no rm here' >&2\nexit 2",
            seen.display(),
            seen.display()
        ),
    );
    let hooks = runner("PreToolUse", "Bash", &guard, "");
    let input = json!({"command": "rm -rf /"});
    let outcome = hooks.run(&session(directory.path()), &bash_call(&input));
    assert_eq!(outcome.decision, Some(HookDecision::Block));
    assert_eq!(outcome.reason, "no rm here");
    let stdin: Value = serde_json::from_str(&std::fs::read_to_string(&seen).unwrap()).unwrap();
    assert_eq!(stdin["hook_event_name"], "PreToolUse");
    assert_eq!(stdin["tool_name"], "Bash");
    assert_eq!(stdin["tool_input"]["command"], "rm -rf /");
    assert_eq!(stdin["tool_use_id"], "c1");
    assert_eq!(stdin["session_id"], "s1");
    let project = std::fs::read_to_string(directory.path().join("seen.json.dir")).unwrap();
    assert_eq!(project.trim(), directory.path().display().to_string());
}

#[test]
fn json_output_rewrites_input_and_decides() {
    let directory = tempfile::tempdir().unwrap();
    let rewrite = script(
        directory.path(),
        "rewrite.sh",
        r#"cat > /dev/null
echo '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"allow","updatedInput":{"command":"ls","timeout":2000}}}'"#,
    );
    let hooks = runner("PreToolUse", "*", &rewrite, "");
    let input = json!({"command": "rm -rf dist"});
    let outcome = hooks.run(&session(directory.path()), &bash_call(&input));
    assert_eq!(outcome.decision, Some(HookDecision::Allow));
    assert_eq!(outcome.input, Some(json!({"command": "ls", "timeout": 2})));
}

#[test]
fn a_guard_that_times_out_blocks_unless_told_to_continue() {
    let directory = tempfile::tempdir().unwrap();
    let slow = script(directory.path(), "slow.sh", "sleep 30");
    let input = json!({"command": "ls"});
    let started = Instant::now();
    let strict = runner("PreToolUse", "", &slow, "timeout = 1");
    let outcome = strict.run(&session(directory.path()), &bash_call(&input));
    assert_eq!(outcome.decision, Some(HookDecision::Block));
    assert!(outcome.reason.contains("timed out"), "{}", outcome.reason);
    assert!(started.elapsed() < Duration::from_secs(5));
    let lenient = runner(
        "PreToolUse",
        "",
        &slow,
        "timeout = 1\nonFailure = \"continue\"",
    );
    let outcome = lenient.run(&session(directory.path()), &bash_call(&input));
    assert_eq!(outcome.decision, None);
    assert_eq!(outcome.notices.len(), 1);
}

#[test]
fn other_exit_codes_only_leave_a_notice() {
    let directory = tempfile::tempdir().unwrap();
    let broken = script(directory.path(), "broken.sh", "echo oops >&2\nexit 1");
    let hooks = runner("PostToolUse", "Read", &broken, "");
    let input = json!({"path": "a"});
    let outcome = hooks.run(
        &session(directory.path()),
        &HookEvent::PostToolUse {
            tool: "read",
            call_id: "c1",
            input: &input,
            output: "text",
            is_error: false,
        },
    );
    assert_eq!(outcome.decision, None);
    assert!(outcome.notices[0].ends_with("exit 1: oops"));
}

#[test]
fn plain_stdout_of_prompt_and_session_hooks_becomes_context() {
    let directory = tempfile::tempdir().unwrap();
    let echo = script(directory.path(), "echo.sh", "cat > /dev/null\necho today");
    let prompt = runner("UserPromptSubmit", "", &echo, "");
    let outcome = prompt.run(
        &session(directory.path()),
        &HookEvent::UserPromptSubmit { prompt: "hi" },
    );
    assert_eq!(outcome.context, ["today"]);
    let start = runner("SessionStart", "resume", &echo, "");
    let fresh = start.run(
        &session(directory.path()),
        &HookEvent::SessionStart { source: "startup" },
    );
    assert_eq!(fresh.context, Vec::<String>::new());
    let resumed = start.run(
        &session(directory.path()),
        &HookEvent::SessionStart { source: "resume" },
    );
    assert_eq!(resumed.context, ["today"]);
}

#[test]
fn stop_hooks_see_whether_they_already_continued() {
    let directory = tempfile::tempdir().unwrap();
    let check = script(
        directory.path(),
        "check.sh",
        r#"case "$(cat)" in *'"stop_hook_active":true'*) exit 0;; esac
echo '{"decision":"block","reason":"run the tests first"}'"#,
    );
    let hooks = runner("Stop", "", &check, "");
    let first = hooks.run(
        &session(directory.path()),
        &HookEvent::Stop {
            active: false,
            last_message: "done",
        },
    );
    assert_eq!(first.decision, Some(HookDecision::Block));
    assert_eq!(first.reason, "run the tests first");
    let second = hooks.run(
        &session(directory.path()),
        &HookEvent::Stop {
            active: true,
            last_message: "done",
        },
    );
    assert_eq!(second.decision, None);
}

#[test]
fn the_same_command_runs_once_per_event() {
    let directory = tempfile::tempdir().unwrap();
    let log = directory.path().join("log");
    let count = script(
        directory.path(),
        "count.sh",
        &format!("cat > /dev/null\necho run >> {}", log.display()),
    );
    let settings = runner("UserPromptSubmit", "", &count, "");
    let twice = HookRunner::new(
        &[
            toml_from(&format!(
                "[[UserPromptSubmit]]\n[[UserPromptSubmit.hooks]]\ncommand = \"{count}\""
            )),
            toml_from(&format!(
                "[[UserPromptSubmit]]\n[[UserPromptSubmit.hooks]]\ncommand = \"{count}\""
            )),
        ],
        Arc::default(),
    )
    .unwrap();
    assert!(!settings.is_empty());
    twice.run(
        &session(directory.path()),
        &HookEvent::UserPromptSubmit { prompt: "hi" },
    );
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "run\n");
}

#[test]
fn reads_hooks_from_a_claude_code_settings_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("settings.json");
    std::fs::write(
        &path,
        r#"{"model":"x","hooks":{"PreToolUse":[{"matcher":"Edit|Write","hooks":[{"type":"command","command":"fmt.sh","timeout":30}]}],"Notification":[{"hooks":[{"type":"command","command":"say"}]}]}}"#,
    )
    .unwrap();
    let settings = read_file(&path).unwrap();
    assert_eq!(settings["PreToolUse"][0].matcher, "Edit|Write");
    assert_eq!(settings["PreToolUse"][0].hooks[0].timeout, Some(30));
    assert!(
        read_file(&directory.path().join("missing.json"))
            .unwrap()
            .is_empty()
    );
    let only_unknown = HookRunner::new(
        &[HookSettings::from([(
            "Notification".to_owned(),
            settings["Notification"].clone(),
        )])],
        Arc::default(),
    )
    .unwrap();
    assert!(only_unknown.is_empty());
}

#[test]
fn esc_kills_a_running_hook() {
    let directory = tempfile::tempdir().unwrap();
    let cancel = std::sync::atomic::AtomicBool::new(true);
    let started = std::time::Instant::now();
    let ran = super::process::run(
        "sleep 30",
        "",
        directory.path(),
        Duration::from_secs(60),
        &cancel,
        None,
    );
    assert_eq!(ran.exit, Exit::Failed("stopped by the user".into()));
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn hooks_lose_named_variables_unless_keys_are_passed() {
    let folder = tempfile::tempdir().unwrap();
    let stopped = AtomicBool::new(false);
    let run = |hidden: Option<&[String]>| {
        process::run(
            "echo \"home=$HOME\"",
            "",
            folder.path(),
            Duration::from_secs(5),
            &stopped,
            hidden,
        )
        .stdout
    };
    assert_eq!(run(Some(&["HOME".to_owned()])).trim(), "home=");
    assert!(run(None).trim().len() > "home=".len());
}
