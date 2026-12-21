use std::sync::atomic::Ordering;

use super::fake::{self, Kind, Seen};
use super::*;

fn config(name: &str, startup_millis: u64, call_millis: u64) -> ServerConfig {
    ServerConfig {
        hidden_environment: Vec::new(),
        name: name.into(),
        command: "unused".into(),
        arguments: vec![],
        environment: BTreeMap::new(),
        startup_timeout: Duration::from_millis(startup_millis),
        call_timeout: Duration::from_millis(call_millis),
    }
}

struct Started {
    servers: Servers,
    seen: Seen,
    context: ToolContext,
    directory: tempfile::TempDir,
}

fn start(kind: Kind, startup_millis: u64, call_millis: u64) -> Started {
    let directory = tempfile::tempdir().unwrap();
    let (connection, seen) = fake::connect(kind);
    let connection = std::sync::Mutex::new(Some(connection));
    let connect: Connect = Arc::new(move || {
        connection
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| "the fake server is gone".to_owned())
    });
    let servers = Servers::start_with(
        vec![(config("fake", startup_millis, call_millis), connect)],
        directory.path().join("blobs"),
    );
    servers.wait_started(Duration::from_secs(10));
    let context = ToolContext::new(directory.path().into(), directory.path().join("spill"));
    Started {
        servers,
        seen,
        context,
        directory,
    }
}

fn methods(seen: &Seen) -> Vec<String> {
    seen.lock()
        .unwrap()
        .iter()
        .map(|message| message["method"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_modern_server_lists_tools_over_pages_with_meta_on_every_request() {
    let started = start(Kind::Modern, 5000, 5000);
    let names: Vec<String> = started
        .servers
        .tool_specs()
        .into_iter()
        .map(|spec| spec.name)
        .collect();
    assert_eq!(
        names[..3],
        ["mcp__fake__echo", "mcp__fake__fail", "mcp__fake__broken"]
    );
    assert_eq!(names.len(), 7);
    assert_eq!(started.servers.read_only_tools(), ["mcp__fake__echo"]);
    assert_eq!(
        methods(&started.seen),
        ["server/discover", "tools/list", "tools/list"]
    );
    assert_eq!(
        started.servers.statuses()[0].state,
        "ready, 7 tools, MCP 2026-07-28"
    );
    let reply = started
        .servers
        .call("mcp__fake__echo", &json!({"text": "hi"}), &started.context);
    assert_eq!(reply, marked("hi", false));
}

#[test]
fn a_legacy_server_gets_initialize_after_the_probe_fails() {
    let started = start(Kind::Legacy, 5000, 5000);
    assert_eq!(
        methods(&started.seen)[..3],
        ["server/discover", "initialize", "notifications/initialized"]
    );
    assert_eq!(
        started.servers.statuses()[0].state,
        "ready, 7 tools, MCP 2025-06-18"
    );
    let seen = started.seen.lock().unwrap();
    assert!(seen[1]["params"].get("_meta").is_none());
    assert_eq!(seen[1]["params"]["protocolVersion"], "2025-11-25");
    drop(seen);
    let reply = started
        .servers
        .call("mcp__fake__echo", &json!({"text": "old"}), &started.context);
    assert_eq!(reply, marked("old", false));
}

#[test]
fn a_legacy_server_that_ignores_the_probe_still_gets_initialized() {
    let started = start(Kind::QuietLegacy, 5000, 5000);
    assert_eq!(
        started.servers.statuses()[0].state,
        "ready, 7 tools, MCP 2025-06-18"
    );
}

#[test]
fn a_modern_server_that_answers_the_probe_late_stays_modern() {
    let started = start(Kind::SlowModern, 5000, 5000);
    assert_eq!(
        started.servers.statuses()[0].state,
        "ready, 7 tools, MCP 2026-07-28"
    );
    assert_eq!(
        methods(&started.seen)[..2],
        ["server/discover", "initialize"]
    );
    let reply = started.servers.call(
        "mcp__fake__echo",
        &json!({"text": "late"}),
        &started.context,
    );
    assert_eq!(reply, marked("late", false));
}

#[test]
fn tool_errors_and_protocol_errors_reach_the_model_as_errors() {
    let started = start(Kind::Modern, 5000, 5000);
    let failed = started
        .servers
        .call("mcp__fake__fail", &json!({}), &started.context);
    assert_eq!(failed, marked("bad date", true));
    let broken = started
        .servers
        .call("mcp__fake__broken", &json!({}), &started.context);
    assert!(
        broken.is_error && broken.text.contains("-32602"),
        "{broken:?}"
    );
    let unknown = started
        .servers
        .call("mcp__fake__nothing", &json!({}), &started.context);
    assert!(unknown.is_error);
}

#[test]
fn images_structured_content_and_long_text_are_shaped_for_the_model() {
    let mut started = start(Kind::Modern, 5000, 5000);
    let picture = started
        .servers
        .call("mcp__fake__picture", &json!({}), &started.context);
    assert_eq!(
        picture.text,
        format!("{UNTRUSTED_NOTE}\na dot\n[image image/png]")
    );
    let [wick_wire::ContentBlock::Image { data, .. }] = picture.images.as_slice() else {
        panic!("{picture:?}");
    };
    let saved = started.directory.path().join("blobs").join(&data.0);
    assert_eq!(std::fs::read(saved).unwrap(), b"png");
    let data = started
        .servers
        .call("mcp__fake__data", &json!({}), &started.context);
    assert!(data.text.contains("\"temperature\": 22"), "{}", data.text);
    started.context.limits.mcp_output_chars = 100;
    let big = started
        .servers
        .call("mcp__fake__big", &json!({}), &started.context);
    assert!(
        big.text.starts_with(&format!("{UNTRUSTED_NOTE}\n1\n2\n"))
            && big.text.contains("full output in"),
        "{}",
        big.text
    );
}

#[test]
fn a_call_that_takes_too_long_is_cancelled_at_the_server() {
    let started = start(Kind::Modern, 5000, 200);
    let begun = Instant::now();
    let reply = started
        .servers
        .call("mcp__fake__slow", &json!({}), &started.context);
    assert!(
        reply.is_error && reply.text.contains("no answer"),
        "{reply:?}"
    );
    assert!(begun.elapsed() < Duration::from_secs(2));
    std::thread::sleep(Duration::from_millis(100));
    let seen = started.seen.lock().unwrap();
    let cancelled = seen.last().unwrap();
    assert_eq!(cancelled["method"], "notifications/cancelled");
    assert_eq!(cancelled["params"]["requestId"], seen[seen.len() - 2]["id"]);
}

#[test]
fn the_cancel_flag_stops_a_running_call() {
    let started = start(Kind::Modern, 5000, 60_000);
    let cancel = Arc::clone(&started.context.cancel);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        cancel.store(true, Ordering::Relaxed);
    });
    let begun = Instant::now();
    let reply = started
        .servers
        .call("mcp__fake__slow", &json!({}), &started.context);
    assert_eq!(reply, ToolReply::text("cancelled by the user", true));
    assert!(begun.elapsed() < Duration::from_secs(2));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        methods(&started.seen).last().unwrap(),
        "notifications/cancelled"
    );
}

#[test]
fn a_silent_server_fails_at_its_startup_timeout_without_blocking() {
    let begun = Instant::now();
    let started = start(Kind::Silent, 300, 5000);
    assert!(begun.elapsed() < Duration::from_secs(2));
    assert_eq!(started.servers.tool_specs(), []);
    let state = &started.servers.statuses()[0].state;
    assert!(state.starts_with("failed"), "{state}");
    let reply = started
        .servers
        .call("mcp__fake__echo", &json!({}), &started.context);
    assert!(reply.is_error && reply.text.contains("fake"));
}

#[test]
fn a_command_that_cannot_start_is_reported() {
    let directory = tempfile::tempdir().unwrap();
    let mut broken = config("missing", 1000, 1000);
    broken.command = "wick-no-such-mcp-server".into();
    let servers = Servers::start(vec![broken], directory.path(), directory.path().into());
    servers.wait_started(Duration::from_secs(5));
    let state = &servers.statuses()[0].state;
    assert!(state.starts_with("failed: cannot start"), "{state}");
}

#[cfg(unix)]
#[test]
fn a_hung_process_is_killed_after_its_startup_timeout() {
    let directory = tempfile::tempdir().unwrap();
    let mut hung = config("hung", 300, 1000);
    hung.command = "sh".into();
    hung.arguments = vec!["-c".into(), "trap '' TERM; sleep 30".into()];
    let begun = Instant::now();
    let servers = Servers::start(vec![hung], directory.path(), directory.path().into());
    servers.wait_started(Duration::from_secs(10));
    assert!(begun.elapsed() < Duration::from_secs(5));
    assert!(servers.statuses()[0].state.starts_with("failed"));
}

fn marked(text: &str, is_error: bool) -> ToolReply {
    ToolReply::text(format!("{UNTRUSTED_NOTE}\n{text}"), is_error)
}

#[test]
fn a_server_restarts_on_demand_and_lists_its_tools_by_their_own_names() {
    let directory = tempfile::tempdir().unwrap();
    let connect: Connect = Arc::new(|| Ok(fake::connect(Kind::Modern).0));
    let servers = Servers::start_with(
        vec![(config("fake", 5000, 5000), connect)],
        directory.path().join("blobs"),
    );
    servers.wait_started(Duration::from_secs(10));
    let tools = servers.tools_of("fake").unwrap();
    assert_eq!(tools[0].0, "echo");
    assert!(servers.tools_of("other").is_none());
    servers.restart("fake").unwrap();
    servers.wait_started(Duration::from_secs(10));
    assert!(servers.statuses()[0].state.starts_with("ready, 7 tools"));
    assert!(servers.restart("other").is_err());
    servers.shutdown();
}
