//! Commands started with `run_in_background`: they run on while the conversation goes on, their
//! output goes to a file, and `bash_output` and `bash_kill` reach them by id. wick stops every
//! one of them when it exits, so a dev server started this way is never left behind.

use std::fmt::Write as _;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use serde_json::Value;

use crate::{ToolContext, ToolOutput};

/// The most output one `bash_output` call returns; older new output is cut from the front.
const READ_LIMIT: usize = 12_000;
/// How far from the end of a log `/jobs` reads for its last lines.
const TAIL_BYTES: u64 = 64 * 1024;

/// One job as `/jobs` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobView {
    pub id: String,
    pub command: String,
    /// `running`, or how it ended.
    pub state: String,
    pub seconds: u64,
    pub last_line: String,
}

#[derive(Default)]
pub struct Jobs {
    entries: Mutex<Vec<Job>>,
    started: AtomicUsize,
    /// The user asked to move the running command to the background.
    background_asked: AtomicBool,
}

/// What a running command printed: kept in memory until it moves to the background, then
/// written to its job's log.
#[derive(Default)]
pub(crate) struct Captured {
    pub bytes: Vec<u8>,
    file: Option<File>,
}

impl Captured {
    pub fn push(&mut self, data: &[u8]) {
        match &mut self.file {
            Some(file) => {
                let _ = file.write_all(data);
            }
            None => self.bytes.extend_from_slice(data),
        }
    }
}

struct Job {
    id: String,
    command: String,
    child: Child,
    log: PathBuf,
    read: u64,
    started: Instant,
    ending: Option<String>,
}

impl Job {
    /// `running`, or how it ended.
    fn state(&mut self) -> String {
        if self.ending.is_none()
            && let Ok(Some(status)) = self.child.try_wait()
        {
            self.ending = Some(status.code().map_or_else(
                || "ended by a signal".to_owned(),
                |code| format!("exited with {code}"),
            ));
        }
        self.ending.clone().unwrap_or_else(|| "running".to_owned())
    }

    /// Stops it, or what it left running in its group when it has already ended.
    fn stop(&mut self) {
        if self.state() == "running" {
            crate::process::stop_group(&mut self.child);
            self.ending = Some("stopped".to_owned());
        } else {
            crate::process::stop_leftovers(&self.child);
        }
    }
}

impl Jobs {
    /// Starts `shell` with its output going to a file in `log_directory`; returns the job's id.
    pub(crate) fn start(
        &self,
        command: &str,
        mut shell: Command,
        log_directory: &Path,
    ) -> Result<String, String> {
        let (id, log) = self.next_log(log_directory)?;
        let file = File::create(&log)
            .map_err(|error| format!("cannot create {}: {error}", log.display()))?;
        let errors = file.try_clone().map_err(|error| error.to_string())?;
        crate::process::remove_secrets(&mut shell);
        shell
            .stdin(Stdio::null())
            .stdout(Stdio::from(file))
            .stderr(Stdio::from(errors));
        let child = crate::process::spawn_group(&mut shell)
            .map_err(|error| format!("cannot start shell: {error}"))?;
        self.keep(&id, command, child, log);
        Ok(id)
    }

    /// Ctrl+B: the command that runs now goes on as a job instead of holding the turn.
    pub fn ask_background(&self) {
        self.background_asked.store(true, Ordering::Relaxed);
    }

    /// True once after `ask_background`.
    pub(crate) fn take_background_ask(&self) -> bool {
        self.background_asked.swap(false, Ordering::Relaxed)
    }

    /// Takes over a command that already runs: what it printed goes to the job's log, and
    /// so does everything it prints from now on.
    pub(crate) fn adopt(
        &self,
        command: &str,
        mut child: Child,
        captured: &Mutex<Captured>,
        log_directory: &Path,
    ) -> Result<String, String> {
        let opened = self.next_log(log_directory).and_then(|(id, log)| {
            let mut file = File::create(&log)
                .map_err(|error| format!("cannot create {}: {error}", log.display()))?;
            let mut captured = captured
                .lock()
                .map_err(|_| "the command's output is broken".to_owned())?;
            file.write_all(&captured.bytes)
                .map_err(|error| format!("cannot write {}: {error}", log.display()))?;
            captured.file = Some(file);
            Ok((id, log))
        });
        match opened {
            Ok((id, log)) => {
                self.keep(&id, command, child, log);
                Ok(id)
            }
            Err(error) => {
                crate::process::stop_group(&mut child);
                Err(error)
            }
        }
    }

    fn next_log(&self, log_directory: &Path) -> Result<(String, PathBuf), String> {
        let number = self.started.fetch_add(1, Ordering::Relaxed) + 1;
        let id = format!("job{number}");
        std::fs::create_dir_all(log_directory)
            .map_err(|error| format!("cannot create {}: {error}", log_directory.display()))?;
        let log = log_directory.join(format!("{id}-{}.log", std::process::id()));
        Ok((id, log))
    }

    fn keep(&self, id: &str, command: &str, child: Child, log: PathBuf) {
        if let Ok(mut jobs) = self.entries.lock() {
            jobs.push(Job {
                id: id.to_owned(),
                command: command.to_owned(),
                child,
                log,
                read: 0,
                started: Instant::now(),
                ending: None,
            });
        }
    }

    /// The output since the last call and the job's state.
    pub fn output(&self, id: &str) -> Result<String, String> {
        self.with_job(id, |job| {
            let state = job.state();
            let mut text = read_from(&job.log, &mut job.read);
            if text.chars().count() > READ_LIMIT {
                let skip = text.chars().count() - READ_LIMIT;
                text = format!(
                    "[… {skip} older characters cut …]\n{}",
                    text.chars().skip(skip).collect::<String>()
                );
            }
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            let _ = write!(
                text,
                "[{id} {state} · full output in {}]",
                job.log.display()
            );
            text
        })
    }

    pub fn kill(&self, id: &str) -> Result<String, String> {
        self.with_job(id, |job| {
            job.stop();
            format!("{id} {}", job.state())
        })
    }

    /// Stops every job still running; wick calls it on the way out.
    /// They all get SIGTERM at once and share one grace period.
    pub fn kill_all(&self) {
        let Ok(mut jobs) = self.entries.lock() else {
            return;
        };
        let groups: Vec<u32> = jobs.iter().map(|job| job.child.id()).collect();
        let running: Vec<bool> = jobs
            .iter_mut()
            .map(|job| job.state() == "running")
            .collect();
        crate::process::stop_groups(&groups, || {
            for job in jobs.iter_mut() {
                let _ = job.child.try_wait();
            }
        });
        for (job, was_running) in jobs.iter_mut().zip(running) {
            job.stop();
            if was_running {
                job.ending = Some("stopped".to_owned());
            }
        }
    }

    /// Every job, oldest first, with the last line it printed.
    pub fn list(&self) -> Vec<JobView> {
        let Ok(mut jobs) = self.entries.lock() else {
            return Vec::new();
        };
        jobs.iter_mut()
            .map(|job| JobView {
                id: job.id.clone(),
                command: job.command.clone(),
                state: job.state(),
                seconds: job.started.elapsed().as_secs(),
                last_line: last_lines(&job.log, 1),
            })
            .collect()
    }

    /// How many jobs still run.
    pub fn running(&self) -> usize {
        self.entries.lock().map_or(0, |mut jobs| {
            jobs.iter_mut()
                .map(Job::state)
                .filter(|state| state == "running")
                .count()
        })
    }

    /// The last `count` lines of a job's output, without moving what `bash_output` has read.
    pub fn tail(&self, id: &str, count: usize) -> Result<String, String> {
        self.with_job(id, |job| last_lines(&job.log, count))
    }

    /// One line per job for `/status`.
    pub fn status_lines(&self) -> Vec<String> {
        let Ok(mut jobs) = self.entries.lock() else {
            return Vec::new();
        };
        jobs.iter_mut()
            .map(|job| {
                let minutes = job.started.elapsed().as_secs() / 60;
                let state = job.state();
                format!("{} {state} · {minutes} min · {}", job.id, job.command)
            })
            .collect()
    }

    fn with_job(
        &self,
        id: &str,
        action: impl FnOnce(&mut Job) -> String,
    ) -> Result<String, String> {
        let mut jobs = self
            .entries
            .lock()
            .map_err(|_| "the job list is broken".to_owned())?;
        let known: Vec<String> = jobs.iter().map(|job| job.id.clone()).collect();
        let job = jobs.iter_mut().find(|job| job.id == id).ok_or_else(|| {
            if known.is_empty() {
                format!("no job {id}; none was started with run_in_background")
            } else {
                format!("no job {id}; jobs: {}", known.join(", "))
            }
        })?;
        Ok(action(job))
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.kill_all();
    }
}

fn read_from(log: &Path, offset: &mut u64) -> String {
    let Ok(mut file) = File::open(log) else {
        return String::new();
    };
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(*offset)).is_err() || file.read_to_end(&mut bytes).is_err() {
        return String::new();
    }
    *offset += bytes.len() as u64;
    String::from_utf8_lossy(&bytes).into_owned()
}

fn last_lines(log: &Path, count: usize) -> String {
    let Ok(mut file) = File::open(log) else {
        return String::new();
    };
    let length = file.metadata().map_or(0, |metadata| metadata.len());
    let mut bytes = Vec::new();
    if file
        .seek(SeekFrom::Start(length.saturating_sub(TAIL_BYTES)))
        .is_err()
        || file.read_to_end(&mut bytes).is_err()
    {
        return String::new();
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    lines[lines.len().saturating_sub(count)..].join("\n")
}

/// `bash` with `run_in_background`: answers at once with the job's id.
pub(crate) fn start(command: &str, shell: Command, context: &ToolContext) -> ToolOutput {
    match context
        .jobs
        .start(command, shell, &context.spill_dir.join("jobs"))
    {
        Ok(id) => ToolOutput::ok(format!(
            "started {id} in the background; bash_output {{\"id\": \"{id}\"}} shows new output, bash_kill stops it"
        )),
        Err(error) => ToolOutput::error(error),
    }
}

pub fn run_output(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let id = arguments["id"].as_str().unwrap_or_default();
    context
        .jobs
        .output(id)
        .map_or_else(ToolOutput::error, ToolOutput::ok)
}

pub fn run_kill(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let id = arguments["id"].as_str().unwrap_or_default();
    context
        .jobs
        .kill(id)
        .map_or_else(ToolOutput::error, ToolOutput::ok)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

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
        let unknown = crate::run("bash_output", &json!({"id": "job9"}), &context);
        assert!(unknown.is_error && unknown.text.contains("jobs: job1"));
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
}
