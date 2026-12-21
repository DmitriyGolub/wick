//! The `DevTools` protocol over one WebSocket: commands wait for their answer, and the events
//! that come meanwhile are kept until someone looks at them.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::websocket::{Received, Socket};

/// How long one command may take before the browser counts as stuck.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);
/// Events kept unread at most; older ones are dropped first.
const EVENT_LIMIT: usize = 500;
/// The error of a command a page dialog stopped: the page waits for the dialog to be answered.
pub const DIALOG_OPEN: &str = "a dialog is open on the page";

pub struct Connection {
    socket: Socket,
    next_id: u64,
    events: Vec<Event>,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub method: String,
    pub session: Option<String>,
    pub params: Value,
}

impl Connection {
    pub fn open(port: u16, path: &str) -> Result<Self, String> {
        Ok(Self {
            socket: Socket::connect(port, path)?,
            next_id: 0,
            events: Vec::new(),
        })
    }

    /// Sends a browser-wide command.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.call_in(None, method, params, COMMAND_TIMEOUT)
    }

    /// Sends a command to the page attached as `session`.
    pub fn page(&mut self, session: &str, method: &str, params: Value) -> Result<Value, String> {
        self.call_in(Some(session), method, params, COMMAND_TIMEOUT)
    }

    pub fn call_in(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({"id": id, "method": method});
        message["params"] = params;
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        self.socket.send(&message.to_string())?;
        let started = Instant::now();
        let seen = self.events.len();
        loop {
            let left = timeout.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Err(format!("the browser did not answer {method} in time"));
            }
            let Some(reply) = self.next(left)? else {
                if session.is_some() && self.dialog_since(seen, session) {
                    return Err(DIALOG_OPEN.into());
                }
                continue;
            };
            if reply["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(error) = reply.get("error") {
                let text = error["message"].as_str().unwrap_or("unknown error");
                return Err(format!("{method}: {text}"));
            }
            return Ok(reply["result"].clone());
        }
    }

    fn dialog_since(&self, seen: usize, session: Option<&str>) -> bool {
        self.events.iter().skip(seen).any(|event| {
            event.method == "Page.javascriptDialogOpening" && event.session.as_deref() == session
        })
    }

    /// Reads for up to `wait`, keeping events; returns a reply to a command when one comes.
    fn next(&mut self, wait: Duration) -> Result<Option<Value>, String> {
        self.socket
            .set_timeout(Some(wait.max(Duration::from_millis(1))));
        let Received::Message(text) = self.socket.receive()? else {
            return Ok(None);
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return Ok(None);
        };
        if value.get("id").is_some() {
            return Ok(Some(value));
        }
        if let Some(method) = value["method"].as_str() {
            if self.events.len() >= EVENT_LIMIT {
                self.events.remove(0);
            }
            self.events.push(Event {
                method: method.to_owned(),
                session: value["sessionId"].as_str().map(str::to_owned),
                params: value["params"].clone(),
            });
        }
        Ok(None)
    }

    /// Reads what came in for up to `wait` without sending anything.
    pub fn pump(&mut self, wait: Duration) -> Result<(), String> {
        let started = Instant::now();
        loop {
            let left = wait.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Ok(());
            }
            self.next(left)?;
        }
    }

    /// Takes the events kept so far, oldest first.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// Whether an event `method` of the page `session` came and is still kept.
    pub fn seen(&self, session: &str, method: &str) -> bool {
        self.events
            .iter()
            .any(|event| event.method == method && event.session.as_deref() == Some(session))
    }

    /// Waits until an event `method` of the page `session` comes, up to `wait`; it stays kept.
    pub fn wait_for(
        &mut self,
        session: &str,
        method: &str,
        wait: Duration,
    ) -> Result<bool, String> {
        let started = Instant::now();
        loop {
            if self.seen(session, method) {
                return Ok(true);
            }
            let left = wait.saturating_sub(started.elapsed());
            if left.is_zero() {
                return Ok(false);
            }
            self.next(left)?;
        }
    }
}
