use super::*;
use serde_json::json;

fn wait_for(jobs: &Jobs, id: &str, text: &str) -> String {
    let mut seen = String::new();
    for _ in 0..100 {
        seen.push_str(&jobs.output(id).unwrap_or_default());
        if seen.contains(text) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    seen
}

#[test]
fn a_background_job_answers_at_once_and_its_output_is_read_in_parts() {
    let directory = tempfile::tempdir().unwrap();
    let context = ToolContext::new(
        directory.path().to_path_buf(),
        directory.path().join("spill"),
    );
    let started = Instant::now();
    let reply = crate::run(
        "bash",
        &json!({"command": "echo first; sleep 0.3; echo second; sleep 30", "run_in_background": true}),
        &context,
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(reply.text.contains("started job1"), "{}", reply.text);
    let first = wait_for(&context.jobs, "job1", "first");
    let second = wait_for(&context.jobs, "job1", "second");
    assert!(first.contains("first") && second.contains("second"));
    assert!(!second.contains("first"), "{first} then {second}");
    assert!(second.contains("job1 running"));
    assert_eq!(context.jobs.status_lines().len(), 1);
    assert_eq!(context.jobs.running(), 1);
    let listed = context.jobs.list();
    assert_eq!(listed[0].last_line, "second");
    assert_eq!(context.jobs.tail("job1", 40).unwrap(), "first\nsecond");
    assert_eq!(context.jobs.output("job1").unwrap().lines().count(), 1);
    let killed = crate::run("bash_kill", &json!({"id": "job1"}), &context);
    assert_eq!(killed.text, "job1 stopped");
    let only = crate::run("bash_output", &json!({}), &context);
    assert!(!only.is_error, "{}", only.text);
    let unknown = crate::run("bash_output", &json!({"id": "job9"}), &context);
    assert!(unknown.is_error && unknown.text.contains("jobs: job1"));
}

#[test]
fn bash_output_waits_for_the_text_or_the_end_of_the_job() {
    let directory = tempfile::tempdir().unwrap();
    let context = ToolContext::new(
        directory.path().to_path_buf(),
        directory.path().join("spill"),
    );
    crate::run(
        "bash",
        &json!({"command": "sleep 0.4; echo server ready; sleep 30", "run_in_background": true}),
        &context,
    );
    let started = Instant::now();
    let ready = crate::run(
        "bash_output",
        &json!({"id": "job1", "wait": 10, "until": "ready"}),
        &context,
    );
    assert!(started.elapsed() < Duration::from_secs(5));
    assert!(ready.text.contains("server ready") && ready.text.contains("job1 running"));
    let started = Instant::now();
    let checked_in = crate::run(
        "bash_output",
        &json!({"id": "job1", "wait": 1, "until": "never"}),
        &context,
    );
    assert!(started.elapsed() >= Duration::from_secs(1));
    assert!(
        checked_in.text.contains("job1 running"),
        "{}",
        checked_in.text
    );
    crate::run(
        "bash",
        &json!({"command": "sleep 0.3", "run_in_background": true}),
        &context,
    );
    let ended = crate::run("bash_output", &json!({"id": "job2", "wait": 10}), &context);
    assert!(ended.text.contains("job2 exited with 0"), "{}", ended.text);
    context.jobs.kill_all();
}

#[test]
fn jobs_stop_when_wick_leaves() {
    let directory = tempfile::tempdir().unwrap();
    let jobs = Jobs::default();
    let mut shell = Command::new("sh");
    shell.args(["-c", "sleep 30"]);
    let id = jobs.start("sleep 30", shell, directory.path()).unwrap();
    jobs.kill_all();
    assert!(jobs.output(&id).unwrap().contains(&format!("{id} stopped")));
}

#[test]
fn what_a_finished_job_left_running_stops_when_wick_leaves() {
    let directory = tempfile::tempdir().unwrap();
    let beats = directory.path().join("beats");
    let jobs = Jobs::default();
    let script = format!(
        "(while :; do echo beat >> {}; sleep 0.05; done) & echo started",
        beats.display()
    );
    let mut shell = Command::new("sh");
    shell.args(["-c", &script]);
    let id = jobs.start("leftover", shell, directory.path()).unwrap();
    wait_for(&jobs, &id, "exited with 0");
    jobs.kill_all();
    let size = || std::fs::metadata(&beats).map_or(0, |metadata| metadata.len());
    let before = size();
    std::thread::sleep(Duration::from_millis(300));
    assert!(before > 0);
    assert_eq!(size(), before);
    assert!(jobs.output(&id).unwrap().contains("exited with 0"));
}
