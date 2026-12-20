//! One MCP server process: JSON-RPC lines over its stdin and stdout, answers matched to
//! requests by id on a reader thread, cancellation and shutdown.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use wick_protocol::rpc::{Outcome, RpcError, RpcMessage};

use super::ServerConfig;

const POLL: Duration = Duration::from_millis(25);
const EXIT_GRACE: Duration = Duration::from_secs(1);
const STDERR_KEPT: usize = 2000;

#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    Rpc(RpcError),
    TimedOut(Duration),
    Cancelled,
    Closed(String),
}

/// A request sent and not answered yet.
pub struct Pending {
    id: u64,
    receiver: Receiver<Outcome>,
}

type Waiters = Arc<Mutex<HashMap<u64, Sender<Outcome>>>>;
type Writer = Arc<Mutex<Option<Box<dyn Write + Send>>>>;

pub struct Connection {
    writer: Writer,
    waiters: Waiters,
    next_id: AtomicU64,
    open: Arc<AtomicBool>,
    stderr: Arc<Mutex<String>>,
    process: Mutex<Option<Child>>,
}

impl Connection {
    /// Starts the server in the project folder with the configured command and environment.
    pub fn spawn(config: &ServerConfig, root: &Path) -> Result<Self, String> {
        let mut command = Command::new(&config.command);
        for name in &config.hidden_environment {
            command.env_remove(name);
        }
        command
            .args(&config.arguments)
            .envs(&config.environment)
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let mut child = command
            .spawn()
            .map_err(|error| format!("cannot start `{}`: {error}", config.command))?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err("the server's pipes are not available".into());
        };
        let connection = Self::over(stdout, stdin);
        connection.keep_stderr(stderr);
        if let Ok(mut process) = connection.process.lock() {
            *process = Some(child);
        }
        Ok(connection)
    }

    /// A connection over any pair of pipes; the tests use it with a server on a thread.
    pub fn over(reader: impl Read + Send + 'static, writer: impl Write + Send + 'static) -> Self {
        let connection = Self {
            writer: Arc::new(Mutex::new(Some(Box::new(writer)))),
            waiters: Arc::new(Mutex::new(HashMap::new())),
            next_id: AtomicU64::new(1),
            open: Arc::new(AtomicBool::new(true)),
            stderr: Arc::new(Mutex::new(String::new())),
            process: Mutex::new(None),
        };
        connection.read_messages(reader);
        connection
    }

    /// Sends a request and waits for its answer, the timeout or the cancel flag, whichever is
    /// first. A request given up on is cancelled at the server.
    pub fn request(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
        cancel: Option<&AtomicBool>,
    ) -> Result<Value, Failure> {
        let pending = self.begin(method, params)?;
        let started = Instant::now();
        loop {
            let remaining = timeout.saturating_sub(started.elapsed());
            if let Some(answer) = self.poll(&pending, remaining.min(POLL)) {
                return answer;
            }
            let ending = if remaining.is_zero() {
                Failure::TimedOut(timeout)
            } else if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                Failure::Cancelled
            } else {
                continue;
            };
            let reason = match ending {
                Failure::Cancelled => "cancelled by the user",
                _ => "timed out",
            };
            self.give_up(&pending, Some(reason));
            return Err(ending);
        }
    }

    /// Sends a request without waiting; `poll` looks for its answer.
    pub fn begin(&self, method: &str, params: Value) -> Result<Pending, Failure> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = channel();
        if let Ok(mut waiters) = self.waiters.lock() {
            waiters.insert(id, sender);
        }
        if !self.open.load(Ordering::Relaxed) {
            self.forget(id);
            return Err(Failure::Closed(self.last_words()));
        }
        if let Err(error) = self.send(&RpcMessage::request(id, method, params)) {
            self.forget(id);
            return Err(Failure::Closed(error));
        }
        Ok(Pending { id, receiver })
    }

    /// The answer if it came within `wait`, `None` if not yet.
    pub fn poll(&self, pending: &Pending, wait: Duration) -> Option<Result<Value, Failure>> {
        match pending.receiver.recv_timeout(wait) {
            Ok(Outcome::Result(result)) => Some(Ok(result)),
            Ok(Outcome::Error(error)) => Some(Err(Failure::Rpc(error))),
            Err(RecvTimeoutError::Disconnected) => Some(Err(Failure::Closed(self.last_words()))),
            Err(RecvTimeoutError::Timeout) => None,
        }
    }

    /// Stops waiting for a request; with a reason the server is told to stop working on it.
    pub fn give_up(&self, pending: &Pending, reason: Option<&str>) {
        self.forget(pending.id);
        if let Some(reason) = reason {
            self.notify(
                "notifications/cancelled",
                json!({"requestId": pending.id, "reason": reason}),
            );
        }
    }

    pub fn notify(&self, method: &str, params: Value) {
        let _ = self.send(&RpcMessage::notification(method, params));
    }

    pub fn is_open(&self) -> bool {
        self.open.load(Ordering::Relaxed)
    }

    /// The end of what the server wrote to stderr, to explain why it stopped.
    pub fn last_words(&self) -> String {
        let stderr = self
            .stderr
            .lock()
            .map_or_else(|_| String::new(), |text| text.trim().to_owned());
        if stderr.is_empty() {
            "the server closed its output".into()
        } else {
            format!("the server stopped: {stderr}")
        }
    }

    /// Closes the server's input, gives it a moment to leave, then kills it with its children.
    pub fn close(&self) {
        if let Ok(mut writer) = self.writer.lock() {
            writer.take();
        }
        let Some(mut child) = self.process.lock().ok().and_then(|mut slot| slot.take()) else {
            return;
        };
        let started = Instant::now();
        while started.elapsed() < EXIT_GRACE {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(POLL);
        }
        kill_group(&mut child);
    }

    fn send(&self, message: &RpcMessage) -> Result<(), String> {
        let line = serde_json::to_string(message).map_err(|error| error.to_string())?;
        write_line(&self.writer, &line)
    }

    fn forget(&self, id: u64) {
        if let Ok(mut waiters) = self.waiters.lock() {
            waiters.remove(&id);
        }
    }

    fn read_messages(&self, reader: impl Read + Send + 'static) {
        let waiters = Arc::clone(&self.waiters);
        let writer = Arc::clone(&self.writer);
        let open = Arc::clone(&self.open);
        std::thread::spawn(move || {
            let mut lines = BufReader::new(reader);
            let mut line = String::new();
            while matches!(lines.read_line(&mut line), Ok(read) if read > 0) {
                if let Ok(message) = serde_json::from_str::<Value>(&line) {
                    handle(message, &waiters, &writer);
                }
                line.clear();
            }
            open.store(false, Ordering::Relaxed);
            if let Ok(mut waiters) = waiters.lock() {
                waiters.clear();
            }
        });
    }

    fn keep_stderr(&self, stderr: impl Read + Send + 'static) {
        let kept = Arc::clone(&self.stderr);
        std::thread::spawn(move || {
            let mut lines = BufReader::new(stderr);
            let mut line = String::new();
            while matches!(lines.read_line(&mut line), Ok(read) if read > 0) {
                if let Ok(mut kept) = kept.lock() {
                    kept.push_str(&line);
                    if kept.len() > STDERR_KEPT {
                        let cut = kept.ceil_char_boundary(kept.len() - STDERR_KEPT);
                        kept.drain(..cut);
                    }
                }
                line.clear();
            }
        });
    }
}

/// Answers go to their waiter; a server's own requests get a reply so it does not wait; other
/// notifications and lines that are not JSON-RPC are dropped.
fn handle(message: Value, waiters: &Waiters, writer: &Writer) {
    if let Some(method) = message["method"].as_str() {
        if let Some(id) = message.get("id") {
            let _ = write_line(writer, &reply_to_server(id, method).to_string());
        }
        return;
    }
    let Ok(RpcMessage::Response { id, outcome, .. }) = serde_json::from_value(message) else {
        return;
    };
    let waiter = waiters
        .lock()
        .ok()
        .and_then(|mut waiters| waiters.remove(&id));
    if let Some(waiter) = waiter {
        let _ = waiter.send(outcome);
    }
}

fn reply_to_server(id: &Value, method: &str) -> Value {
    if method == "ping" {
        return json!({"jsonrpc": "2.0", "id": id, "result": {}});
    }
    json!({"jsonrpc": "2.0", "id": id, "error": {
        "code": -32601, "message": format!("wick does not support {method}"),
    }})
}

fn write_line(writer: &Writer, line: &str) -> Result<(), String> {
    let mut writer = writer
        .lock()
        .map_err(|_| "the connection is broken".to_owned())?;
    let pipe = writer
        .as_mut()
        .ok_or_else(|| "the connection is closed".to_owned())?;
    pipe.write_all(line.as_bytes())
        .and_then(|()| pipe.write_all(b"\n"))
        .and_then(|()| pipe.flush())
        .map_err(|error| format!("cannot write to the server: {error}"))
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
