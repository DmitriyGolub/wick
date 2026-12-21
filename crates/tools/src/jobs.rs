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
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::{ToolContext, ToolOutput};

/// The most output one `bash_output` call returns; older new output is cut from the front.
const READ_LIMIT: usize = 12_000;
/// How often `wait` looks at a job again.
const WAIT_POLL: Duration = Duration::from_millis(100);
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

/// Something long-lived the session runs besides commands, such as the browser: listed with the
/// jobs while it runs, and stopped with them.
pub trait Resource: Send + Sync {
    fn view(&self) -> Option<JobView>;
    fn stop(&self) -> String;
    fn tail(&self) -> String;
}

#[derive(Default)]
pub struct Jobs {
    entries: Mutex<Vec<Job>>,
    resources: Mutex<Vec<std::sync::Arc<dyn Resource>>>,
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
        crate::process::without_prompts(&mut shell);
        crate::login_path::use_login_path(&mut shell);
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

    pub fn add_resource(&self, resource: std::sync::Arc<dyn Resource>) {
        if let Ok(mut resources) = self.resources.lock() {
            resources.push(resource);
        }
    }

    fn resource(&self, id: &str) -> Option<std::sync::Arc<dyn Resource>> {
        let resources = self.resources.lock().ok()?;
        resources
            .iter()
            .find(|resource| resource.view().is_some_and(|view| view.id == id))
            .cloned()
    }

    fn resource_views(&self) -> Vec<JobView> {
        self.resources.lock().map_or_else(
            |_| Vec::new(),
            |resources| {
                resources
                    .iter()
                    .filter_map(|resource| resource.view())
                    .collect()
            },
        )
    }

    pub fn kill(&self, id: &str) -> Result<String, String> {
        if let Some(resource) = self.resource(id) {
            return Ok(resource.stop());
        }
        self.with_job(id, |job| {
            job.stop();
            format!("{id} {}", job.state())
        })
    }

    /// Stops every job still running; wick calls it on the way out.
    /// They all get SIGTERM at once and share one grace period.
    pub fn kill_all(&self) {
        let resources = self.resources.lock().map(|resources| resources.clone());
        for resource in resources.into_iter().flatten() {
            resource.stop();
        }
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

    /// Returns once the job has ended, its unread output holds `until`, `limit` has passed or
    /// the user cancelled. Reads nothing: `output` still returns all of it.
    pub fn wait(
        &self,
        id: &str,
        until: Option<&str>,
        limit: Duration,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let started = Instant::now();
        loop {
            let settled = self.with_job(id, |job| {
                let ended = job.state() != "running";
                let mut offset = job.read;
                let seen =
                    until.is_some_and(|text| read_from(&job.log, &mut offset).contains(text));
                ended || seen
            })?;
            if settled || started.elapsed() >= limit || cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            std::thread::sleep(WAIT_POLL);
        }
    }

    /// Every job, oldest first, with the last line it printed.
    pub fn list(&self) -> Vec<JobView> {
        let Ok(mut jobs) = self.entries.lock() else {
            return Vec::new();
        };
        let mut views: Vec<JobView> = jobs
            .iter_mut()
            .map(|job| JobView {
                id: job.id.clone(),
                command: job.command.clone(),
                state: job.state(),
                seconds: job.started.elapsed().as_secs(),
                last_line: last_lines(&job.log, 1),
            })
            .collect();
        drop(jobs);
        views.extend(self.resource_views());
        views
    }

    /// How many jobs still run.
    pub fn running(&self) -> usize {
        let commands = self.entries.lock().map_or(0, |mut jobs| {
            jobs.iter_mut()
                .map(Job::state)
                .filter(|state| state == "running")
                .count()
        });
        commands + self.resource_views().len()
    }

    /// The last `count` lines of a job's output, without moving what `bash_output` has read.
    pub fn tail(&self, id: &str, count: usize) -> Result<String, String> {
        if let Some(resource) = self.resource(id) {
            return Ok(resource.tail());
        }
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

    fn with_job<T>(&self, id: &str, action: impl FnOnce(&mut Job) -> T) -> Result<T, String> {
        let mut jobs = self
            .entries
            .lock()
            .map_err(|_| "the job list is broken".to_owned())?;
        let known: Vec<String> = jobs.iter().map(|job| job.id.clone()).collect();
        let only = (id.is_empty() && known.len() == 1).then(|| known[0].clone());
        let id = only.as_deref().unwrap_or(id);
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
    let seconds = arguments["wait"]
        .as_u64()
        .unwrap_or(0)
        .min(context.limits.job_wait_max_secs);
    if seconds > 0 {
        let until = arguments["until"].as_str().filter(|text| !text.is_empty());
        let limit = Duration::from_secs(seconds);
        if let Err(error) = context.jobs.wait(id, until, limit, &context.cancel) {
            return ToolOutput::error(error);
        }
    }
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
mod tests;
