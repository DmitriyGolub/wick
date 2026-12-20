//! Which protocol a server speaks. Modern servers (2026-07-28) take the version in `_meta` of
//! every request and answer `server/discover`; legacy servers (2025-11-25 and earlier) need
//! `initialize` and `notifications/initialized` first. The stdio probe follows the spec: a
//! discover result or a modern error means modern, any other error means legacy, and silence
//! leads to `initialize` while the probe may still be answered.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::connection::{Connection, Failure, Pending};

pub const MODERN_VERSIONS: &[&str] = &["2026-07-28"];
pub const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// How long the probe alone waits before `initialize` is sent next to it.
const PROBE_TIMEOUT: Duration = if cfg!(test) {
    Duration::from_millis(200)
} else {
    Duration::from_secs(3)
};
const POLL: Duration = Duration::from_millis(20);
const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;
const MISSING_CLIENT_CAPABILITY: i64 = -32021;
const HEADER_MISMATCH: i64 = -32020;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Era {
    Modern(String),
    Legacy(String),
}

impl Era {
    pub fn version(&self) -> &str {
        match self {
            Self::Modern(version) | Self::Legacy(version) => version,
        }
    }

    /// Request parameters with the per-request metadata a modern server requires.
    pub fn params(&self, mut body: Value) -> Value {
        if let (Self::Modern(version), Some(fields)) = (self, body.as_object_mut()) {
            fields.insert("_meta".into(), modern_meta(version));
        }
        body
    }
}

fn client_info() -> Value {
    json!({"name": "wick", "version": env!("CARGO_PKG_VERSION")})
}

fn modern_meta(version: &str) -> Value {
    json!({
        "io.modelcontextprotocol/protocolVersion": version,
        "io.modelcontextprotocol/clientInfo": client_info(),
        "io.modelcontextprotocol/clientCapabilities": {},
    })
}

pub fn negotiate(connection: &Connection, deadline: Instant) -> Result<Era, String> {
    let probe = Era::Modern(MODERN_VERSIONS[0].into()).params(json!({}));
    let discover = connection
        .begin("server/discover", probe)
        .map_err(|failure| describe(&failure))?;
    let early = connection.poll(&discover, left(deadline)?.min(PROBE_TIMEOUT));
    let still_waiting = match early.map(classify) {
        Some(Probe::Decided(era)) => return era,
        Some(Probe::Legacy) => None,
        None => Some(discover),
    };
    let initialize = begin_initialize(connection)?;
    race(connection, still_waiting, initialize, deadline)
}

enum Probe {
    Decided(Result<Era, String>),
    Legacy,
}

/// The spec's reading of the probe's answer: a result or a modern error decides, anything
/// else means a legacy server.
fn classify(answer: Result<Value, Failure>) -> Probe {
    match answer {
        Ok(result) => Probe::Decided(pick_modern(&result["supportedVersions"])),
        Err(Failure::Rpc(error)) if error.code == UNSUPPORTED_PROTOCOL_VERSION => {
            Probe::Decided(pick_modern(&error.data["supported"]))
        }
        Err(Failure::Rpc(error))
            if matches!(error.code, MISSING_CLIENT_CAPABILITY | HEADER_MISMATCH) =>
        {
            Probe::Decided(Err(format!("the server refused wick: {}", error.message)))
        }
        Err(Failure::Closed(reason)) => Probe::Decided(Err(reason)),
        Err(_) => Probe::Legacy,
    }
}

/// A probe still unanswered may come from a legacy server that ignores it or from a modern
/// server that is slow to start, so `initialize` goes out too and the first answer that decides
/// wins. A modern server refuses `initialize`; a legacy one never answers the probe.
fn race(
    connection: &Connection,
    mut discover: Option<Pending>,
    initialize: Pending,
    deadline: Instant,
) -> Result<Era, String> {
    let mut initialize = Some(initialize);
    let mut refused = String::from("no answer to server/discover or initialize");
    while left(deadline).is_ok() && (discover.is_some() || initialize.is_some()) {
        if let Some(answer) = discover
            .as_ref()
            .and_then(|probe| connection.poll(probe, POLL))
        {
            discover = None;
            if let Probe::Decided(era) = classify(answer) {
                return era;
            }
        }
        let answer = initialize
            .as_ref()
            .and_then(|pending| connection.poll(pending, POLL));
        match answer {
            Some(Ok(result)) => return finish_initialize(connection, &result),
            Some(Err(failure)) => {
                initialize = None;
                refused = format!("initialize failed: {}", describe(&failure));
            }
            None => {}
        }
    }
    for pending in [discover, initialize].into_iter().flatten() {
        connection.give_up(&pending, None);
    }
    Err(refused)
}

fn pick_modern(supported: &Value) -> Result<Era, String> {
    let offered: Vec<&str> = supported.as_array().map_or_else(Vec::new, |versions| {
        versions.iter().filter_map(Value::as_str).collect()
    });
    MODERN_VERSIONS
        .iter()
        .find(|version| offered.contains(version))
        .map(|version| Era::Modern((*version).to_owned()))
        .ok_or_else(|| mismatch(&offered))
}

fn begin_initialize(connection: &Connection) -> Result<Pending, String> {
    let params = json!({
        "protocolVersion": LEGACY_VERSIONS[0],
        "capabilities": {},
        "clientInfo": client_info(),
    });
    connection
        .begin("initialize", params)
        .map_err(|failure| describe(&failure))
}

fn finish_initialize(connection: &Connection, result: &Value) -> Result<Era, String> {
    let version = result["protocolVersion"].as_str().unwrap_or_default();
    if !LEGACY_VERSIONS.contains(&version) {
        return Err(mismatch(&[version]));
    }
    connection.notify("notifications/initialized", json!({}));
    Ok(Era::Legacy(version.to_owned()))
}

fn describe(failure: &Failure) -> String {
    match failure {
        Failure::Rpc(error) => error.message.clone(),
        Failure::TimedOut(_) | Failure::Cancelled => "no answer".into(),
        Failure::Closed(reason) => reason.clone(),
    }
}

fn mismatch(offered: &[&str]) -> String {
    let ours: Vec<&str> = MODERN_VERSIONS
        .iter()
        .chain(LEGACY_VERSIONS)
        .copied()
        .collect();
    format!(
        "the server speaks MCP {}; wick speaks {}",
        offered.join(", "),
        ours.join(", ")
    )
}

fn left(deadline: Instant) -> Result<Duration, String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        Err("no answer in time".into())
    } else {
        Ok(remaining)
    }
}
