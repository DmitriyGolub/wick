//! Streaming HTTP to a model provider on its own thread.

use std::io::BufReader;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use serde_json::Value;
use ureq::Agent;
use ureq::config::AutoHeaderValue;

use crate::chat::ChunkDecoder;
use crate::errors::{network_error, retry_after_ms, status_error, transient};
use crate::gate::RequestGate;
use crate::sse::read_events;
use crate::{StopReason, StreamEvent, WireError};

#[derive(Debug, Clone)]
pub struct Endpoint {
    /// The provider's name for messages, such as `openrouter`.
    pub provider: String,
    pub base_url: String,
    pub api_key: Option<String>,
    pub idle_timeout: Duration,
}

#[derive(Clone)]
pub struct Client {
    agent: Agent,
    gate: RequestGate,
    priority: crate::Priority,
}

impl Client {
    pub fn new() -> Self {
        let agent = Agent::config_builder()
            .tls_config(crate::tls::config())
            .http_status_as_error(false)
            .accept_encoding(AutoHeaderValue::None)
            .timeout_connect(Some(Duration::from_secs(15)))
            .user_agent(concat!("wick/", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self {
            agent,
            gate: RequestGate::default(),
            priority: crate::Priority::Main,
        }
    }

    /// The same client, sharing the gate, for work the conversation handed off: its requests
    /// wait while the conversation's own are waiting.
    #[must_use]
    pub fn for_helper(&self) -> Self {
        Self {
            priority: crate::Priority::Helper,
            ..self.clone()
        }
    }

    /// The limit on model requests at once, shared by every clone of this client.
    pub fn gate(&self) -> &RequestGate {
        &self.gate
    }

    pub(crate) fn agent(&self) -> &Agent {
        &self.agent
    }

    /// Starts a Chat Completions request. Events arrive on the returned channel and always
    /// end with `Done` or `Error`. Setting `cancel` stops the stream at the next read.
    pub fn stream_chat(
        &self,
        endpoint: &Endpoint,
        body: Value,
        cancel: Arc<AtomicBool>,
    ) -> Receiver<StreamEvent> {
        let (sender, receiver) = channel();
        let agent = self.agent.clone();
        let endpoint = endpoint.clone();
        let gate = self.gate.clone();
        let priority = self.priority;
        std::thread::spawn(move || {
            let Some(_permit) = gate.enter(&cancel, priority) else {
                let _ = sender.send(StreamEvent::Done {
                    stop: StopReason::Cancelled,
                });
                return;
            };
            let last = match run_chat(&agent, &endpoint, &body, &cancel, &sender) {
                Ok(()) => return,
                Err(error) => StreamEvent::Error(error),
            };
            let _ = sender.send(last);
        });
        receiver
    }
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

fn run_chat(
    agent: &Agent,
    endpoint: &Endpoint,
    body: &Value,
    cancel: &AtomicBool,
    sender: &Sender<StreamEvent>,
) -> Result<(), WireError> {
    let url = format!(
        "{}/chat/completions",
        endpoint.base_url.trim_end_matches('/')
    );
    let mut request = agent
        .post(&url)
        .config()
        .timeout_per_read(Some(endpoint.idle_timeout))
        .build()
        .header("content-type", "application/json");
    if let Some(key) = &endpoint.api_key {
        request = request.header("authorization", format!("Bearer {key}"));
    }
    let response = request
        .send(body.to_string())
        .map_err(|error| network_error(&endpoint.provider, &endpoint.base_url, &error))?;
    let status = response.status().as_u16();
    if status >= 400 {
        let retry_after = retry_after_ms(response.headers());
        let text = response.into_body().read_to_string().unwrap_or_default();
        let model = body["model"].as_str().unwrap_or_default();
        return Err(status_error(
            status,
            &text,
            retry_after,
            &endpoint.provider,
            model,
        ));
    }
    let reader = BufReader::new(response.into_body().into_reader());
    read_stream(reader, cancel, sender)
}

/// Sends the reply's events on; an error the server sends inside the stream, or a stream that
/// closes before the reply ended, comes back as the error.
fn read_stream(
    reader: impl std::io::BufRead,
    cancel: &AtomicBool,
    sender: &Sender<StreamEvent>,
) -> Result<(), WireError> {
    let mut decoder = ChunkDecoder::default();
    let mut cancelled = false;
    let mut failure = None;
    let done = read_events(reader, |data| {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            return false;
        }
        let Ok(chunk) = serde_json::from_str::<Value>(data) else {
            return true;
        };
        decoder.decode(&chunk).into_iter().all(|event| match event {
            StreamEvent::Error(error) => {
                failure = Some(error);
                false
            }
            event => sender.send(event).is_ok(),
        })
    })
    .map_err(|error| transient(format!("stream broke: {error}"), None))?;
    if let Some(error) = failure {
        return Err(error);
    }
    if cancelled {
        let _ = sender.send(StreamEvent::Done {
            stop: StopReason::Cancelled,
        });
        return Ok(());
    }
    if !done && !decoder.has_finish_reason() {
        return Err(transient(
            "the server closed the stream before the reply ended".into(),
            None,
        ));
    }
    for event in decoder.finish() {
        let _ = sender.send(event);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
