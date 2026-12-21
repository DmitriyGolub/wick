//! One request to the model: the body built from the conversation, transient failures retried
//! after a pause, and the cache doctor watching both ends.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde_json::Value;
use wick_wire::chat::{ChatRequest, request_body, takes_cache_key};
use wick_wire::{Message, ToolSpec, WireError};

use super::draft::{self, Draft};
use super::{Agent, Host, parallel};
use crate::bus::AgentEvent;

const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
];
const LONGEST_RETRY_WAIT: Duration = Duration::from_secs(60);

/// Whether `base_url` is a server on this machine.
fn is_local(base_url: &str) -> bool {
    let host = base_url
        .split("://")
        .nth(1)
        .unwrap_or(base_url)
        .split('/')
        .next()
        .unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(name, _)| name);
    matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "0.0.0.0")
}

impl Agent {
    pub(super) fn request(&self, messages: &[Message], tools: &[ToolSpec]) -> Value {
        let cache_key = takes_cache_key(&self.target.endpoint.base_url)
            .then(|| self.cache_key())
            .flatten();
        request_body(&ChatRequest {
            model: &self.target.model,
            system: &self.system,
            messages,
            tools,
            max_tokens: self.target.max_tokens,
            blobs: self.sees_images.then_some(self.blobs.as_path()),
            cache_breakpoints: self.target.cache_breakpoints,
            effort: self
                .target
                .effort
                .map(|effort| (effort, self.target.reasoning_field)),
            replay_reasoning: self.target.reasoning_field
                == wick_wire::ReasoningField::LocalTemplate,
            cache_key: cache_key.as_deref(),
        })
    }

    /// The session's id; a subagent, whose log sits in a folder named after its parent's
    /// session, takes the parent's id, since it starts from the parent's prefix.
    fn cache_key(&self) -> Option<String> {
        let path = &self.session.as_ref()?.path;
        let named = if self.subagent {
            path.parent()?.file_name()?
        } else {
            path.file_stem()?
        };
        Some(named.to_string_lossy().into_owned())
    }

    /// Sends `body` with the cache doctor watching: it compares the request with the last one
    /// and the reply's cached tokens with what could have been reused.
    pub(super) fn send_checked(
        &mut self,
        host: &mut dyn Host,
        body: &Value,
        early: Option<&mut parallel::Speculation>,
    ) -> Result<Draft, WireError> {
        if let Some(line) = self.cache.before_request(body) {
            host.event(AgentEvent::CacheMiss(line));
        }
        let draft = self.stream_with_retries(host, body, early)?;
        let endpoint = &self.target.endpoint;
        let remote = (!is_local(&endpoint.base_url)).then_some(endpoint.provider.as_str());
        if let Some(line) = self.cache.after_reply(draft.usage, remote) {
            host.event(AgentEvent::CacheMiss(line));
        }
        Ok(draft)
    }

    fn stream_with_retries(
        &self,
        host: &mut dyn Host,
        body: &Value,
        mut early: Option<&mut parallel::Speculation>,
    ) -> Result<Draft, WireError> {
        let mut attempt = 0;
        loop {
            let events = self.client.stream_chat(
                &self.target.endpoint,
                body.clone(),
                Arc::clone(&self.cancel),
            );
            let repeated_lines = self.loops.repeated_lines;
            match draft::collect(
                &events,
                host,
                &self.cancel,
                early.as_deref_mut(),
                repeated_lines,
            ) {
                Err(WireError::Transient {
                    message,
                    retry_after_ms,
                }) if attempt < RETRY_DELAYS.len() => {
                    let wait = retry_after_ms
                        .map_or(RETRY_DELAYS[attempt], Duration::from_millis)
                        .min(LONGEST_RETRY_WAIT);
                    attempt += 1;
                    host.event(AgentEvent::Notice(format!(
                        "{message}; retry {attempt} of {} in {}s",
                        RETRY_DELAYS.len(),
                        wait.as_secs()
                    )));
                    if self.wait_or_cancel(wait) {
                        return Ok(Draft::cancelled());
                    }
                }
                other => return other,
            }
        }
    }

    fn wait_or_cancel(&self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        while Instant::now() < deadline {
            if self.cancel.load(Ordering::Relaxed) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        false
    }
}
