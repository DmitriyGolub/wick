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
    let mut output = execute(command, arguments, context);
    if output.is_error
        && let Some(note) = crate::missing::note(&output.text)
    {
        output.text.push_str(&note);
    }
    if broad_search(command) {
        output.text.insert_str(0, BROAD_SEARCH);
    }
    if opens_a_page(command) {
        output.text.push_str(OPENS_A_PAGE);
    }
    if cfg!(target_os = "macos") && bsd_sed_in_place(command) {
        output.text.push_str(BSD_SED);
    }
    output
}

fn execute(command: &str, arguments: &Value, context: &ToolContext) -> ToolOutput {
    let cwd = arguments["cwd"].as_str().map_or_else(
        || context.root.clone(),
        |directory| context.resolve(directory),
    );
    let patience = Patience::of(arguments, context);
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
    let ending = wait(&mut child, &patience, context, &output);
    if let Ending::Backgrounded | Ending::Yielded(_) = ending {
        return to_background(command, child, &output, &ending, context);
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

/// When a call returns while its command still runs, and when it kills it.
struct Patience {
    /// None when the model set a `timeout` and no `wait`: the call waits for the end.
    yield_after: Option<Duration>,
    /// Only when the model asks for it with `timeout`.
    kill_after: Option<Duration>,
}

impl Patience {
    fn of(arguments: &Value, context: &ToolContext) -> Self {
        let kill_after = arguments["timeout"].as_u64().map(Duration::from_secs);
        let default_wait = kill_after
            .is_none()
            .then_some(context.limits.bash_yield_secs);
        Self {
            yield_after: arguments["wait"]
                .as_u64()
                .or(default_wait)
                .map(Duration::from_secs),
            kill_after,
        }
    }
}

/// Said before the output of a recursive search over the home folder or the whole disk.
const BROAD_SEARCH: &str = "note: this searched the home folder or the whole disk recursively, which takes minutes; search the project or a named folder instead\n";

/// Said after a command that hands a web address to the desktop: the model sees none of it.
const OPENS_A_PAGE: &str = "\nnote: this opened the page in the user's browser, where you cannot see it; to look at it yourself, use the browser tool (open, then snapshot)";

/// Said after `sed -i` without a backup suffix on macOS, where the next word becomes the suffix.
const BSD_SED: &str = "\nnote: macOS sed takes the word after -i as a backup suffix, so this may have failed or left a backup file named with it; write `sed -i '' 'script' file`, or change source files with edit";

/// `sed -i` whose next word is not the empty suffix `''` or `""`.
fn bsd_sed_in_place(command: &str) -> bool {
    command.split(['|', ';', '&', '\n']).any(|part| {
        let words: Vec<&str> = part.split_whitespace().collect();
        words.first() == Some(&"sed")
            && words
                .windows(2)
                .any(|pair| pair[0] == "-i" && !matches!(pair[1], "''" | "\"\""))
    })
}

/// `open`, `xdg-open` or `start` given a web address.
fn opens_a_page(command: &str) -> bool {
    command.split(['|', ';', '&', '\n']).any(|part| {
        let mut words = part.split_whitespace();
        let program = words.next().unwrap_or_default();
        ["open", "xdg-open", "start"].contains(&program)
            && words.any(|word| word.trim_matches(['\'', '"']).starts_with("http"))
    })
}

/// A recursive `grep`, `rg`, `find` or `du` over `~`, `$HOME`, `/` or `/Users`.
fn broad_search(command: &str) -> bool {
    command.split(['|', ';', '&', '\n']).any(|part| {
        let words: Vec<&str> = part
            .split_whitespace()
            .map(|word| word.trim_matches(['\'', '"']))
            .collect();
        let program = words.first().copied().unwrap_or_default();
        let recursive = match program {
            "rg" | "find" | "du" => true,
            "grep" | "egrep" => words.iter().any(|word| {
                (word.starts_with('-') && !word.starts_with("--") && word.contains(['r', 'R']))
                    || *word == "--recursive"
            }),
            _ => false,
        };
        recursive
            && words.iter().skip(1).any(|word| {
                let word = word.trim_end_matches('/');
                matches!(word, "" | "~" | "$HOME" | "${HOME}" | "/Users" | "/home")
            })
    })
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
    /// It ran past the call's wait and became a job; it still runs.
    Yielded(Duration),
}

/// Ctrl+B, or a command that ran past the call's wait: it goes on as a job, and the model
/// hears how to reach it; past the wait, it also gets the output so far.
fn to_background(
    command: &str,
    child: Child,
    output: &Mutex<Captured>,
    ending: &Ending,
    context: &ToolContext,
) -> ToolOutput {
    context.report_progress("");
    let so_far = output.lock().map_or_else(
        |_| String::new(),
        |captured| String::from_utf8_lossy(&captured.bytes).into_owned(),
    );
    let log_directory = context.spill_dir.join("jobs");
    let id = match context.jobs.adopt(command, child, output, &log_directory) {
        Ok(id) => id,
        Err(error) => return ToolOutput::error(error),
    };
    let reach =
        format!("bash_output {{\"id\": \"{id}\"}} with wait or until reads on, bash_kill stops it");
    let Ending::Yielded(after) = ending else {
        return ToolOutput::ok(format!(
            "the user moved this command to the background; it still runs. {reach}\n\
moved to background as {id}"
        ));
    };
    let shown = crate::output::shorten(&so_far, context.limits.bash_output_chars, "bash", context);
    let gap = if shown.is_empty() || shown.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    ToolOutput::ok(format!(
        "{shown}{gap}{reach}\nstill running after {}s as {id}",
        after.as_secs()
    ))
}

fn start(mut shell: Command, cwd: &std::path::Path) -> std::io::Result<Child> {
    crate::process::remove_secrets(&mut shell);
    crate::process::without_prompts(&mut shell);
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
    patience: &Patience,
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
        let elapsed = started.elapsed();
        let killed = patience.kill_after.filter(|limit| elapsed >= *limit);
        let waited = patience.yield_after.is_some_and(|limit| elapsed >= limit);
        if killed.is_none() && waited {
            return Ending::Yielded(elapsed);
        }
        let ending = if context.cancel.load(Ordering::Relaxed) {
            Ending::Cancelled
        } else if let Some(limit) = killed {
            Ending::TimedOut(limit)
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
        Ending::Backgrounded | Ending::Yielded(_) => ("still running".to_owned(), false),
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
    fn git_does_not_wait_for_a_password() {
        let directory = tempfile::tempdir().unwrap();
        let output = run(
            &json!({"command": "echo prompt=$GIT_TERMINAL_PROMPT"}),
            &test_context(directory.path()),
        );
        assert!(output.text.starts_with("prompt=0"), "{}", output.text);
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
    fn a_command_past_its_wait_goes_on_as_a_job() {
        let directory = tempfile::tempdir().unwrap();
        let context = test_context(directory.path());
        let started = Instant::now();
        let output = run(
            &json!({"command": "echo first; sleep 0.5; echo second; sleep 30", "wait": 1}),
            &context,
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(!output.is_error, "{}", output.text);
        assert!(output.text.contains("first"), "{}", output.text);
        assert!(output.text.contains("as job1"), "{}", output.text);
        assert!(output.text.contains("bash_kill"), "{}", output.text);
        assert!(
            context
                .jobs
                .output("job1")
                .unwrap()
                .contains("job1 running")
        );
        context.jobs.kill_all();
    }

    #[test]
    fn recursive_searches_of_the_home_folder_are_named() {
        assert!(broad_search("grep -rn foo ~ 2>/dev/null"));
        assert!(broad_search("find / -name '*.toml'"));
        assert!(broad_search("cd x && rg needle $HOME/"));
        assert!(broad_search("du -sh /Users"));
        assert!(!broad_search("grep -rn foo src"));
        assert!(!broad_search("grep -n foo ~/notes.txt"));
        assert!(!broad_search("ls ~"));
        assert!(opens_a_page("open http://localhost:5173"));
        assert!(opens_a_page("sleep 2 && xdg-open 'https://example.com'"));
        assert!(!opens_a_page("open src/main.ts"));
        assert!(bsd_sed_in_place("sed -i '40,92d' src/world/dungeon.ts"));
        assert!(bsd_sed_in_place("cd x && sed -i -E 's/a/b/' f.ts"));
        assert!(!bsd_sed_in_place("sed -i '' 's/a/b/' f.ts"));
        assert!(!bsd_sed_in_place("sed -n '1,5p' f.ts"));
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
