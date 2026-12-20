use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::{ToolContext, ToolOutput};

const POLL: Duration = Duration::from_millis(25);
const SECRET_SUFFIXES: &[&str] = &["_API_KEY", "_TOKEN", "_SECRET"];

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
    let mut child = match shell(command).current_dir(&cwd).spawn() {
        Ok(child) => child,
        Err(error) => return ToolOutput::error(format!("cannot start shell: {error}")),
    };
    let output = Arc::new(Mutex::new(Vec::new()));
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
    let ending = wait(&mut child, timeout, context);
    for reader in readers.into_iter().flatten() {
        let _ = reader.join();
    }
    let bytes = output
        .lock()
        .map_or_else(|_| Vec::new(), |bytes| bytes.clone());
    report(&String::from_utf8_lossy(&bytes), &ending, context)
}

enum Ending {
    Exited(Option<i32>),
    TimedOut(Duration),
    Cancelled,
}

fn shell(command: &str) -> Command {
    let mut shell = if cfg!(windows) {
        let mut shell = Command::new("powershell");
        shell.args(["-NoProfile", "-Command", command]);
        shell
    } else {
        let mut shell = Command::new("sh");
        shell.args(["-c", command]);
        shell
    };
    for (name, _) in std::env::vars() {
        if SECRET_SUFFIXES.iter().any(|suffix| name.ends_with(suffix)) {
            shell.env_remove(name);
        }
    }
    shell
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut shell, 0);
    shell
}

fn collect(
    mut pipe: impl Read + Send + 'static,
    output: Arc<Mutex<Vec<u8>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut buffer = [0u8; 8192];
        while let Ok(read) = pipe.read(&mut buffer) {
            if read == 0 {
                break;
            }
            if let Ok(mut output) = output.lock() {
                output.extend_from_slice(&buffer[..read]);
            }
        }
    })
}

fn wait(child: &mut Child, timeout: Duration, context: &ToolContext) -> Ending {
    let started = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Ending::Exited(status.code());
        }
        let ending = if context.cancel.load(Ordering::Relaxed) {
            Ending::Cancelled
        } else if started.elapsed() >= timeout {
            Ending::TimedOut(timeout)
        } else {
            std::thread::sleep(POLL);
            continue;
        };
        kill_group(child);
        return ending;
    }
}

fn kill_group(child: &mut Child) {
    #[cfg(unix)]
    {
        let group = format!("-{}", child.id());
        let _ = Command::new("kill").args(["-KILL", "--", &group]).status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn report(output: &str, ending: &Ending, context: &ToolContext) -> ToolOutput {
    let limit = context.limits.bash_output_chars;
    let total = output.chars().count();
    let mut text = if total > limit {
        let tail: String = output.chars().skip(total - limit).collect();
        let saved = spill(output, context)
            .map_or_else(String::new, |path| format!(", full output in {path}"));
        format!("… {} earlier characters cut{saved}\n{tail}", total - limit)
    } else {
        output.to_owned()
    };
    let (status, is_error) = match ending {
        Ending::Exited(Some(0)) => ("exit 0".to_owned(), false),
        Ending::Exited(Some(code)) => (format!("exit {code}"), true),
        Ending::Exited(None) => ("killed by a signal".to_owned(), true),
        Ending::TimedOut(after) => (
            format!("timed output after {}s, killed (exit 124)", after.as_secs()),
            true,
        ),
        Ending::Cancelled => ("cancelled by the user".to_owned(), true),
    };
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&status);
    ToolOutput { text, is_error }
}

fn spill(output: &str, context: &ToolContext) -> Option<String> {
    std::fs::create_dir_all(&context.spill_dir).ok()?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis();
    let path = context.spill_dir.join(format!("bash-{stamp}.log"));
    std::fs::write(&path, output).ok()?;
    Some(path.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn test_context(directory: &std::path::Path) -> ToolContext {
        ToolContext::new(directory.to_path_buf(), directory.join("spill"))
    }

    #[cfg(unix)]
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

    #[cfg(unix)]
    #[test]
    fn kills_on_timeout_with_children() {
        let directory = tempfile::tempdir().unwrap();
        let started = Instant::now();
        let output = run(
            &json!({"command": "sleep 30 & sleep 30", "timeout": 1}),
            &test_context(directory.path()),
        );
        assert!(output.text.contains("timed output"), "{}", output.text);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn keeps_the_tail_and_spills_the_rest() {
        let directory = tempfile::tempdir().unwrap();
        let mut context = test_context(directory.path());
        context.limits.bash_output_chars = 10;
        let output = run(&json!({"command": "seq 1 100"}), &context);
        assert!(
            output.text.contains("full output in") && output.text.contains("100\nexit 0"),
            "{}",
            output.text
        );
    }
}
