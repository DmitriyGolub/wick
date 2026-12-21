use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::jobs::Captured;
use crate::sandbox::{self, Confinement};
use crate::{ToolContext, ToolOutput};

const POLL: Duration = Duration::from_millis(25);
/// How often the running tool line shows the newest output.
const LIVE_EVERY: Duration = Duration::from_millis(250);
/// Lines of the newest output it shows, each cut to `LIVE_CHARACTERS`.
const LIVE_LINES: usize = 4;
const LIVE_CHARACTERS: usize = 160;
const LEFT_RUNNING: &str = "programs the command left running in the background were stopped; \
start servers and watchers with \"run_in_background\": true";

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let Some(command) = arguments["command"].as_str() else {
        return ToolOutput::error("command is required");
    };
    let cwd = arguments["cwd"].as_str().map_or_else(
        || context.root.clone(),
        |directory| context.resolve(directory),
    );
    let limit = context.limits.bash_timeout_max_secs;
    let timeout = Duration::from_secs(
        arguments["timeout"]
            .as_u64()
            .unwrap_or(context.limits.bash_timeout_secs)
            .min(limit),
    );
    let escalated = arguments["unsandboxed"].as_bool() == Some(true);
    let mut launch = sandbox::launch(command, &cwd, context, escalated);
    if arguments["run_in_background"].as_bool() == Some(true) {
        launch.command.current_dir(&cwd);
        let notice = sandbox::notice(&launch.confinement).unwrap_or_default();
        let mut output = crate::jobs::start(command, launch.command, context);
        output.text.insert_str(0, &notice);
        return output;
    }
    context.jobs.take_background_ask();
    let mut child = match start(launch.command, &cwd) {
        Ok(child) => child,
        Err(error) => return ToolOutput::error(format!("cannot start shell: {error}")),
    };
    let output = Arc::new(Mutex::new(Captured::default()));
    let readers = [
        child
            .stdout
            .take()
            .map(|pipe| collect(pipe, Arc::clone(&output))),
        child
            .stderr
            .take()
            .map(|pipe| collect(pipe, Arc::clone(&output))),
    ];
    let ending = wait(&mut child, timeout, context, &output);
    if matches!(ending, Ending::Backgrounded) {
        return to_background(command, child, &output, context);
    }
    let left_running = matches!(ending, Ending::Exited(_) | Ending::Signalled(_))
        && crate::process::stop_leftovers(&child);
    for reader in readers.into_iter().flatten() {
        let _ = reader.join();
    }
    context.report_progress("");
    let bytes = output
        .lock()
        .map_or_else(|_| Vec::new(), |captured| captured.bytes.clone());
    let mut output = report(&String::from_utf8_lossy(&bytes), &ending, context);
    if left_running {
        output.text.push('\n');
        output.text.push_str(LEFT_RUNNING);
    }
    let crash = crash(&ending);
    explain(&mut output, &launch.confinement, &bytes, crash, context);
    output
}

/// The crash signal the command died of, by itself or as the shell's exit code 128 + signal.
fn crash(ending: &Ending) -> Option<&'static str> {
    match ending {
        Ending::Signalled(signal) => sandbox::crash_signal(*signal),
        Ending::Exited(Some(code)) => code.checked_sub(128).and_then(sandbox::crash_signal),
        _ => None,
    }
}

/// Says when the sandbox was missing, and when it probably caused a failure.
fn explain(
    output: &mut ToolOutput,
    confinement: &Confinement,
    bytes: &[u8],
    crash: Option<&str>,
    context: &ToolContext,
) {
    if let Some(notice) = sandbox::notice(confinement) {
        output.text.insert_str(0, &notice);
    }
    if !output.is_error || !matches!(confinement, Confinement::Sandboxed) {
        return;
    }
    let text = String::from_utf8_lossy(bytes);
    if let Some(hint) = sandbox::blocked_hint(&text, &context.sandbox, crash) {
        output.text.push('\n');
        output.text.push_str(&hint);
    }
}

enum Ending {
    Exited(Option<i32>),
    /// Ended by a signal it did not get from wick.
    Signalled(i32),
    TimedOut(Duration),
    Cancelled,
    /// The user moved it to the background; it still runs.
    Backgrounded,
}

/// Ctrl+B: the command goes on as a job, and the model hears how to reach it.
fn to_background(
    command: &str,
    child: Child,
    output: &Mutex<Captured>,
    context: &ToolContext,
) -> ToolOutput {
    context.report_progress("");
    let log_directory = context.spill_dir.join("jobs");
    match context.jobs.adopt(command, child, output, &log_directory) {
        Ok(id) => ToolOutput::ok(format!(
            "the user moved this command to the background; it still runs. bash_output \
{{\"id\": \"{id}\"}} shows its output so far and what comes next, bash_kill stops it\n\
moved to background as {id}"
        )),
        Err(error) => ToolOutput::error(error),
    }
}

fn start(mut shell: Command, cwd: &std::path::Path) -> std::io::Result<Child> {
    crate::process::remove_secrets(&mut shell);
    crate::login_path::use_login_path(&mut shell);
    shell
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    crate::process::spawn_group(&mut shell)
}

fn collect(
    mut pipe: impl Read + Send + 'static,
    output: Arc<Mutex<Captured>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        while let Ok(read) = pipe.read(&mut buffer) {
            if read == 0 {
                break;
            }
            if let Ok(mut output) = output.lock() {
                output.push(&buffer[..read]);
            }
        }
    })
}

fn wait(
    child: &mut Child,
    timeout: Duration,
    context: &ToolContext,
    output: &Mutex<Captured>,
) -> Ending {
    let started = Instant::now();
    let mut shown = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return sandbox::signal_of(status)
                .map_or(Ending::Exited(status.code()), Ending::Signalled);
        }
        if shown.elapsed() >= LIVE_EVERY {
            shown = Instant::now();
            if let Ok(captured) = output.lock() {
                context.report_progress(&live_tail(&captured.bytes));
            }
        }
        if context.jobs.take_background_ask() {
            return Ending::Backgrounded;
        }
        let ending = if context.cancel.load(Ordering::Relaxed) {
            Ending::Cancelled
        } else if started.elapsed() >= timeout {
            Ending::TimedOut(timeout)
        } else {
            std::thread::sleep(POLL);
            continue;
        };
        crate::process::stop_group(child);
        return ending;
    }
}

/// How many lines the output has so far, then its newest lines; a line redrawn with `\r`, as a
/// progress bar is, shows as it looks now.
fn live_tail(bytes: &[u8]) -> String {
    let start = bytes.len().saturating_sub(LIVE_LINES * LIVE_CHARACTERS * 4);
    let text = String::from_utf8_lossy(&bytes[start..]);
    let lines: Vec<String> = text
        .lines()
        .map(|line| line.rsplit('\r').next().unwrap_or(line))
        .map(plain)
        .filter(|line| !line.trim().is_empty())
        .collect();
    let newest = &lines[lines.len().saturating_sub(LIVE_LINES)..];
    if newest.is_empty() {
        return String::new();
    }
    let count = bytes.split(|byte| *byte == b'\n').count() - 1;
    let counted = if count == 1 {
        "1 line".to_owned()
    } else {
        format!("{count} lines")
    };
    format!("{counted}\n{}", newest.join("\n"))
}

/// A line without terminal escape sequences and control characters, cut to `LIVE_CHARACTERS`.
fn plain(line: &str) -> String {
    let mut text = String::new();
    let mut characters = line.chars();
    while let Some(character) = characters.next() {
        if character == '\u{1b}' {
            if characters.next() == Some('[') {
                characters
                    .by_ref()
                    .find(|ending| ('@'..='~').contains(ending));
            }
        } else if !character.is_control() || character == '\t' {
            text.push(character);
        }
    }
    text.chars().take(LIVE_CHARACTERS).collect()
}

fn report(output: &str, ending: &Ending, context: &ToolContext) -> ToolOutput {
    let mut text =
        crate::output::shorten(output, context.limits.bash_output_chars, "bash", context);
    let (status, is_error) = match ending {
        Ending::Exited(Some(0)) => ("exit 0".to_owned(), false),
        Ending::Exited(Some(code)) => (format!("exit {code}"), true),
        Ending::Exited(None) => ("killed by a signal".to_owned(), true),
        Ending::Signalled(signal) => (format!("killed by signal {signal}"), true),
        Ending::TimedOut(after) => (
            format!("timed out after {}s, killed (exit 124)", after.as_secs()),
            true,
        ),
        Ending::Cancelled => ("cancelled by the user".to_owned(), true),
        Ending::Backgrounded => ("moved to the background".to_owned(), false),
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&status);
    ToolOutput {
        text,
        is_error,
        images: Vec::new(),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;

    fn test_context(directory: &std::path::Path) -> ToolContext {
        ToolContext::new(directory.to_path_buf(), directory.join("spill"))
    }

    #[test]
    fn reports_exit_code_and_output() {
        let directory = tempfile::tempdir().unwrap();
        let output = run(
            &json!({"command": "echo hi; echo oops >&2; exit 3"}),
            &test_context(directory.path()),
        );
        assert!(output.is_error);
        assert!(
            output.text.contains("hi")
                && output.text.contains("oops")
                && output.text.ends_with("exit 3")
        );
    }

    #[test]
    fn a_crash_exit_in_the_sandbox_asks_to_leave_it() {
        let directory = tempfile::tempdir().unwrap();
        let output = run(
            &json!({"command": "exit 134"}),
            &test_context(directory.path()),
        );
        let sandboxed = !output.text.contains("sandbox: off");
        assert!(
            !sandboxed || output.text.contains(sandbox::CRASHED_IN_SANDBOX),
            "{}",
            output.text
        );
        let plain = run(
            &json!({"command": "exit 3"}),
            &test_context(directory.path()),
        );
        assert!(!plain.text.contains(sandbox::CRASHED_IN_SANDBOX));
    }

    #[test]
    fn shows_the_newest_lines_while_it_runs() {
        assert_eq!(
            live_tail(b"one\ntwo\r\x1b[2Kthree\n\nfour\nfive\nsix\n"),
            "6 lines\nthree\nfour\nfive\nsix"
        );
        assert_eq!(live_tail(b""), "");
    }

    #[test]
    fn a_program_left_running_with_an_ampersand_is_stopped() {
        let directory = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let output = run(
            &json!({"command": "sleep 30 & echo started"}),
            &test_context(directory.path()),
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        let bubblewrap_ended_them =
            cfg!(target_os = "linux") && !output.text.contains("sandbox: off");
        assert!(
            bubblewrap_ended_them || output.text.contains("run_in_background"),
            "{}",
            output.text
        );
    }

    #[test]
    fn ctrl_b_moves_a_running_command_to_a_job_that_keeps_its_output() {
        let directory = tempfile::tempdir().unwrap();
        let context = Arc::new(test_context(directory.path()));
        let asking = Arc::clone(&context);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            asking.jobs.ask_background();
        });
        let started = Instant::now();
        let output = run(
            &json!({"command": "echo first; sleep 0.6; echo second; sleep 30"}),
            &context,
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(
            output.text.contains("background as job1"),
            "{}",
            output.text
        );
        std::thread::sleep(Duration::from_millis(900));
        let seen = context.jobs.output("job1").unwrap();
        assert!(seen.contains("first") && seen.contains("second"), "{seen}");
        assert!(seen.contains("job1 running"), "{seen}");
        context.jobs.kill_all();
    }

    #[test]
    fn kills_on_timeout_with_children() {
        let directory = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let output = run(
            &json!({"command": "sleep 30 & sleep 30", "timeout": 1}),
            &test_context(directory.path()),
        );
        assert!(output.text.contains("timed out"), "{}", output.text);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn keeps_the_start_and_the_end_and_spills_the_rest() {
        let directory = tempfile::tempdir().unwrap();
        let mut context = test_context(directory.path());
        context.limits.bash_output_chars = 10;
        let output = run(&json!({"command": "seq 1 100"}), &context);
        let body = output
            .text
            .split_once("\n1\n")
            .map_or(output.text.as_str(), |(notice, _)| {
                &output.text[notice.len() + 1..]
            });
        assert!(
            body.starts_with("1\n2\n")
                && output.text.contains("full output in")
                && output.text.contains("100\nexit 0"),
            "{}",
            output.text
        );
    }
}
