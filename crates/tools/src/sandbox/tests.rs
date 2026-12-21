use std::path::PathBuf;

use super::*;

fn sample() -> Grants {
    Grants {
        writable: vec![PathBuf::from("/work/app"), PathBuf::from("/private/tmp")],
        protected: vec![PathBuf::from("/work/app/.git/hooks")],
    }
}

#[test]
fn reads_codex_mode_names() {
    assert_eq!(
        SandboxMode::parse("workspace-write"),
        Some(SandboxMode::WorkspaceWrite)
    );
    assert_eq!(SandboxMode::parse("read-only"), Some(SandboxMode::ReadOnly));
    assert_eq!(
        SandboxMode::parse("danger-full-access"),
        Some(SandboxMode::Off)
    );
    assert_eq!(SandboxMode::parse("off"), Some(SandboxMode::Off));
    assert_eq!(SandboxMode::parse("loose"), None);
}

#[test]
fn profile_passes_paths_as_parameters_and_closes_protected_ones_last() {
    let (profile, parameters) = seatbelt::profile(&sample(), false);
    assert!(profile.starts_with("(version 1)\n(allow default)\n(deny file-write*)\n"));
    assert!(profile.contains(
        "(allow file-write* (subpath (param \"WRITABLE_0\")) (subpath (param \"WRITABLE_1\")))"
    ));
    let allowed = profile.find("WRITABLE_0").unwrap();
    let protected = profile
        .find("(deny file-write* (subpath (param \"PROTECTED_0\")))")
        .unwrap();
    assert!(protected > allowed, "{profile}");
    assert!(profile.contains("(deny network*)\n"));
    assert!(profile.ends_with("(allow network-outbound (remote ip \"localhost:*\"))\n"));
    assert!(!profile.contains("/work/app"));
    assert_eq!(
        parameters,
        [
            ("WRITABLE_0".into(), PathBuf::from("/work/app")),
            ("WRITABLE_1".into(), PathBuf::from("/private/tmp")),
            ("PROTECTED_0".into(), PathBuf::from("/work/app/.git/hooks")),
        ]
    );
}

#[test]
fn profile_keeps_the_network_when_allowed_and_writes_nothing_without_grants() {
    let (profile, parameters) = seatbelt::profile(&Grants::default(), true);
    assert!(!profile.contains("network"));
    assert!(!profile.contains("WRITABLE"));
    assert_eq!(parameters, []);
}

#[test]
fn bubblewrap_binds_the_system_read_only_and_the_project_writable() {
    let arguments: Vec<String> =
        bubblewrap::arguments(&sample(), false, Path::new("/work/app/src"), "make")
            .into_iter()
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
    let joined = arguments.join(" ");
    assert!(joined.starts_with("--new-session --die-with-parent --ro-bind / / --dev /dev"));
    assert!(joined.contains("--unshare-net"));
    assert!(joined.contains(
        "--bind /work/app /work/app --bind /private/tmp /private/tmp \
         --ro-bind /work/app/.git/hooks /work/app/.git/hooks"
    ));
    assert!(joined.ends_with("--chdir /work/app/src -- /bin/sh -c make"));
    let with_network = bubblewrap::arguments(&sample(), true, Path::new("/"), "make");
    assert!(
        !with_network
            .iter()
            .any(|argument| argument == "--unshare-net")
    );
}

#[test]
fn grants_resolve_links_and_skip_missing_paths() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("project");
    std::fs::create_dir_all(root.join(".git/hooks")).unwrap();
    let spill = directory.path().join("spill");
    let open = grants(&Sandbox::default(), &root, &spill);
    let real_root = root.canonicalize().unwrap();
    assert_eq!(open.writable[0], real_root);
    assert!(spill.is_dir());
    assert!(open.writable.iter().all(|path| path.is_absolute()));
    if cfg!(target_os = "macos") {
        assert_eq!(open.protected[0], real_root.join(".git/hooks"));
        assert!(open.protected.contains(&real_root.join(".mcp.json")));
    } else {
        assert_eq!(open.protected, [real_root.join(".git/hooks")]);
    }
    let read_only = Sandbox {
        mode: SandboxMode::ReadOnly,
        ..Sandbox::default()
    };
    assert_eq!(grants(&read_only, &root, &spill), Grants::default());
}

#[test]
fn opens_the_listed_tool_caches_that_exist() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join(".cache/pip")).unwrap();
    let sandbox = Sandbox {
        tool_caches: [".cache/pip", ".cache/uv"].map(String::from).into(),
        ..Sandbox::default()
    };
    let caches = cache_folders(&sandbox, home.path());
    assert_eq!(
        caches,
        [
            home.path().join(".cache/pip"),
            home.path().join(".cache/uv")
        ]
    );
}

#[test]
fn finds_the_macos_cache_next_to_the_temporary_folder() {
    assert_eq!(
        user_cache(Path::new("/var/folders/ab/xyz/T")),
        Some(PathBuf::from("/var/folders/ab/xyz/C"))
    );
    assert_eq!(user_cache(Path::new("/tmp")), None);
}

#[test]
fn hints_only_at_failures_a_sandbox_causes() {
    let sandbox = Sandbox::default();
    let hint = blocked_hint("sh: /etc/x: Operation not permitted", &sandbox, None).unwrap();
    assert!(hint.contains("\"unsandboxed\": true") && hint.contains("no network"));
    assert!(blocked_hint("error[E0308]: mismatched types", &sandbox, None).is_none());
    let output = format!("sh: /etc/x: Operation not permitted\nexit 1\n{hint}");
    assert_eq!(
        blocked_reason(&output).unwrap(),
        "sh: /etc/x: Operation not permitted · the sandbox allows writes only in the project \
         and temporary folders, no network beyond this machine"
    );
    assert_eq!(blocked_reason("exit 1"), None);
}

#[test]
fn a_crash_signal_tells_the_model_to_leave_the_sandbox() {
    assert_eq!(crash_signal(6), Some("SIGABRT"));
    assert_eq!(crash_signal(11), Some("SIGSEGV"));
    assert_eq!(crash_signal(9), None);
    assert_eq!(crash_signal(15), None);
    let hint = blocked_hint("", &Sandbox::default(), Some("SIGABRT")).unwrap();
    assert!(hint.starts_with("sandbox: this may have been blocked"));
    assert!(hint.contains(CRASHED_IN_SANDBOX) && hint.contains("SIGABRT"));
    assert!(blocked_reason(&format!("exit 134\n{hint}")).is_some());
}

#[cfg(target_os = "macos")]
mod macos {
    use serde_json::json;

    use crate::{ToolContext, run};

    fn outside() -> tempfile::TempDir {
        let caches = std::path::Path::new(&std::env::var("HOME").unwrap()).join("Library/Caches");
        tempfile::tempdir_in(caches).unwrap()
    }

    fn context(root: &std::path::Path) -> ToolContext {
        ToolContext::new(root.to_path_buf(), root.join(".spill"))
    }

    #[test]
    fn writes_inside_the_project_and_not_outside() {
        let project = tempfile::tempdir().unwrap();
        let elsewhere = outside();
        let context = context(project.path());
        let inside = run("bash", &json!({"command": "echo hi > a.txt"}), &context);
        assert!(!inside.is_error, "{}", inside.text);
        assert!(project.path().join("a.txt").exists());
        let target = elsewhere.path().join("b.txt");
        let command = format!("echo hi > '{}'", target.display());
        let blocked = run("bash", &json!({"command": command}), &context);
        assert!(blocked.is_error, "{}", blocked.text);
        assert!(
            blocked.text.contains("\"unsandboxed\": true"),
            "{}",
            blocked.text
        );
        assert!(!target.exists());
        let approved = run(
            "bash",
            &json!({"command": command, "unsandboxed": true}),
            &context,
        );
        assert!(!approved.is_error, "{}", approved.text);
        assert!(target.exists());
    }

    #[test]
    fn an_added_folder_becomes_writable() {
        let project = tempfile::tempdir().unwrap();
        let shared = outside();
        let context = context(project.path());
        let target = shared.path().join("c.txt");
        let command = format!("echo hi > '{}'", target.display());
        let blocked = run("bash", &json!({"command": command}), &context);
        assert!(blocked.is_error, "{}", blocked.text);
        context.add_directory(shared.path().to_path_buf());
        let allowed = run("bash", &json!({"command": command}), &context);
        assert!(!allowed.is_error, "{}", allowed.text);
        assert!(target.exists());
        assert_eq!(crate::probe_sandbox(project.path()), Ok(()));
    }

    #[test]
    fn keeps_git_hooks_closed() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(project.path().join(".git/hooks")).unwrap();
        let output = run(
            "bash",
            &json!({"command": "echo boom > .git/hooks/pre-commit"}),
            &context(project.path()),
        );
        assert!(output.is_error, "{}", output.text);
        assert!(!project.path().join(".git/hooks/pre-commit").exists());
        let output = run(
            "bash",
            &json!({"command": "echo '{}' > .mcp.json"}),
            &context(project.path()),
        );
        assert!(output.is_error, "{}", output.text);
        assert!(!project.path().join(".mcp.json").exists());
    }

    #[test]
    fn cuts_the_network_but_keeps_loopback() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let project = tempfile::tempdir().unwrap();
        let context = context(project.path());
        let local = format!("/usr/bin/nc -z -w 2 127.0.0.1 {port}");
        let allowed = run("bash", &json!({"command": local}), &context);
        assert!(!allowed.is_error, "{}", allowed.text);
        let outside = "/usr/bin/nc -z -w 2 1.1.1.1 443";
        let blocked = run("bash", &json!({"command": outside}), &context);
        assert!(blocked.is_error, "{}", blocked.text);
    }

    #[test]
    fn signals_only_what_the_command_started() {
        let mut stranger = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let project = tempfile::tempdir().unwrap();
        let command = format!(
            "/bin/sleep 30 & own=$!; kill {}; kill $own && echo own stopped",
            stranger.id()
        );
        let output = run(
            "bash",
            &json!({"command": command}),
            &context(project.path()),
        );
        assert!(output.text.contains("own stopped"), "{}", output.text);
        assert!(stranger.try_wait().unwrap().is_none(), "{}", output.text);
        stranger.kill().unwrap();
    }

    #[test]
    fn a_server_started_in_the_sandbox_answers_inside_it() {
        let project = tempfile::tempdir().unwrap();
        let command = "/usr/bin/nc -l 127.0.0.1 47891 >/dev/null & sleep 0.3; /usr/bin/nc -z -w 2 127.0.0.1 47891";
        let output = run(
            "bash",
            &json!({"command": command}),
            &context(project.path()),
        );
        assert!(output.text.contains("exit 0"), "{}", output.text);
    }

    #[test]
    fn writes_to_the_python_bytecode_cache() {
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        let cache = home.join("Library/Caches/com.apple.python");
        if !cache.is_dir() {
            return;
        }
        let project = tempfile::tempdir().unwrap();
        let probe = cache.join(format!("wick-probe-{}", std::process::id()));
        let command = format!("touch '{}' && rm '{}'", probe.display(), probe.display());
        let sandbox = crate::Sandbox {
            tool_caches: ["Library/Caches/com.apple.python".to_owned()].into(),
            ..crate::Sandbox::default()
        };
        let output = run(
            "bash",
            &json!({"command": command}),
            &context(project.path()).with_sandbox(sandbox),
        );
        assert!(!output.is_error, "{}", output.text);
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use serde_json::json;

    use crate::{ToolContext, run};

    fn outside() -> tempfile::TempDir {
        tempfile::tempdir_in(std::env::var("HOME").unwrap()).unwrap()
    }

    fn context(root: &std::path::Path) -> ToolContext {
        ToolContext::new(root.to_path_buf(), root.join(".spill"))
    }

    #[test]
    #[ignore = "needs bubblewrap with user namespaces; the sandbox CI job runs it"]
    fn bubblewrap_starts_here() {
        let probe = super::super::bubblewrap::available();
        assert!(probe.is_ok(), "{probe:?}");
    }

    #[test]
    #[ignore = "needs bubblewrap with user namespaces; the sandbox CI job runs it"]
    fn writes_inside_the_project_and_not_outside() {
        let project = outside();
        let elsewhere = outside();
        let context = context(project.path());
        let inside = run("bash", &json!({"command": "echo hi > a.txt"}), &context);
        assert!(!inside.is_error, "{}", inside.text);
        assert!(project.path().join("a.txt").exists());
        let target = elsewhere.path().join("b.txt");
        let command = format!("echo hi > '{}'", target.display());
        let blocked = run("bash", &json!({"command": command}), &context);
        assert!(blocked.is_error, "{}", blocked.text);
        assert!(!target.exists());
        let approved = run(
            "bash",
            &json!({"command": command, "unsandboxed": true}),
            &context,
        );
        assert!(!approved.is_error, "{}", approved.text);
        assert!(target.exists());
    }

    #[test]
    #[ignore = "needs bubblewrap with user namespaces; the sandbox CI job runs it"]
    fn keeps_git_hooks_closed() {
        let project = outside();
        std::fs::create_dir_all(project.path().join(".git/hooks")).unwrap();
        let output = run(
            "bash",
            &json!({"command": "echo boom > .git/hooks/pre-commit"}),
            &context(project.path()),
        );
        assert!(output.is_error, "{}", output.text);
        assert!(!project.path().join(".git/hooks/pre-commit").exists());
    }

    #[test]
    #[ignore = "needs bubblewrap with user namespaces; the sandbox CI job runs it"]
    fn cuts_the_network_unless_allowed() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let project = outside();
        let command = format!("nc -z -w 2 127.0.0.1 {port}");
        let mut context = context(project.path());
        let blocked = run("bash", &json!({"command": command}), &context);
        assert!(blocked.is_error, "{}", blocked.text);
        context.sandbox.network = true;
        let allowed = run("bash", &json!({"command": command}), &context);
        assert!(!allowed.is_error, "{}", allowed.text);
    }
}
