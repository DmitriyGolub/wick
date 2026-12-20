//! Streaming HTTP to a model provider on its own thread.

use std::io::BufReader;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use serde_json::Value;
use ureq::Agent;
use ureq::config::AutoHeaderValue;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::chat::ChunkDecoder;
use crate::sse::read_events;
use crate::{StopReason, StreamEvent, WireError};

#[derive(Debug, Clone)]
pub struct Endpoint {
    pub base_url: String,
    pub api_key: Option<String>,
    pub idle_timeout: Duration,
}

#[derive(Clone)]
pub struct Client {
    agent: Agent,
}

impl Client {
    pub fn new() -> Self {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let agent = Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .accept_encoding(AutoHeaderValue::None)
            .timeout_connect(Some(Duration::from_secs(15)))
            .user_agent(concat!("wick/", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self { agent }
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
        std::thread::spawn(move || {
            let last = match run_chat(&agent, &endpoint, &body, &cancel, &sender) {
                Ok(()) => return,
                Err(error) => StreamEvent::Error(error),
            };
            let _ = sender.send(last);
        });
        receiver
    }
}

impl Client {
    pub(crate) fn agent(&self) -> &Agent {
        &self.agent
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
        .map_err(|error| network_error(&error, &endpoint.base_url))?;
    let status = response.status().as_u16();
    if status >= 400 {
        let retry_after = retry_after_ms(response.headers());
        let text = response.into_body().read_to_string().unwrap_or_default();
        return Err(status_error(status, &text, retry_after));
    }
    let reader = BufReader::new(response.into_body().into_reader());
    let mut decoder = ChunkDecoder::default();
    let mut cancelled = false;
    read_events(reader, |data| {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            return false;
        }
        let Ok(chunk) = serde_json::from_str::<Value>(data) else {
            return true;
        };
        decoder
            .decode(&chunk)
            .into_iter()
            .all(|event| sender.send(event).is_ok())
    })
    .map_err(|error| transient(format!("stream broke: {error}"), None))?;
    let end = if cancelled {
        vec![StreamEvent::Done {
            stop: StopReason::Cancelled,
        }]
    } else {
        decoder.finish()
    };
    for event in end {
        let _ = sender.send(event);
    }
    Ok(())
}

fn transient(message: String, retry_after_ms: Option<u64>) -> WireError {
    WireError::Transient {
        message,
        retry_after_ms,
    }
}

/// A refused connection means nothing listens there: waiting will not help, so it is not
/// retried, and the message names the address.
fn network_error(error: &ureq::Error, base_url: &str) -> WireError {
    let text = error.to_string();
    if text.to_ascii_lowercase().contains("connection refused") {
        return permanent(
            format!("nothing answers at {base_url}"),
            "start the model server, or pick another model with /model",
        );
    }
    transient(format!("network ({base_url}): {text}"), None)
}

fn retry_after_ms(headers: &ureq::http::HeaderMap) -> Option<u64> {
    let seconds: u64 = headers
        .get("retry-after")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(seconds.saturating_mul(1000))
}

fn status_error(status: u16, body: &str, retry_after_ms: Option<u64>) -> WireError {
    let message = format!("HTTP {status}: {}", short(body));
    let quota_gone = body.contains("insufficient_quota") || body.contains("billing");
    match status {
        429 if !quota_gone => transient(message, retry_after_ms),
        500..=599 => transient(message, retry_after_ms),
        401 | 403 => permanent(message, "check the API key for this provider"),
        404 => permanent(message, "check the model name and base_url"),
        429 => permanent(message, "the plan or quota is used up"),
        _ => permanent(message, "the provider rejected the request"),
    }
}

fn permanent(message: String, hint: &str) -> WireError {
    WireError::Permanent {
        message,
        hint: hint.into(),
    }
}

fn short(body: &str) -> String {
    body.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_rate_limits_from_used_up_quota() {
        assert!(matches!(
            status_error(429, "slow down", Some(2000)),
            WireError::Transient { .. }
        ));
        assert!(matches!(
            status_error(429, "{\"code\":\"insufficient_quota\"}", None),
            WireError::Permanent { .. }
        ));
        assert!(matches!(
            status_error(503, "", None),
            WireError::Transient { .. }
        ));
        assert!(matches!(
            status_error(401, "", None),
            WireError::Permanent { .. }
        ));
    }
}
