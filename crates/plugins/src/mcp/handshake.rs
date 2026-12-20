//! Which protocol a server speaks. Modern servers (2026-07-28) take the version in `_meta` of
//! every request and answer `server/discover`; legacy servers (2025-11-25 and earlier) need
//! `initialize` and `notifications/initialized` first. The stdio probe follows the spec: a
//! discover result or a modern error means modern, any other error or silence means legacy.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::connection::{Connection, Failure};

pub const MODERN_VERSIONS: &[&str] = &["2026-07-28"];
pub const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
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
    let wait = left(deadline)?.min(PROBE_TIMEOUT);
    match connection.request("server/discover", probe, wait, None) {
        Ok(result) => pick_modern(&result["supportedVersions"]),
        Err(Failure::Rpc(error)) if error.code == UNSUPPORTED_PROTOCOL_VERSION => {
            pick_modern(&error.data["supported"])
        }
        Err(Failure::Rpc(error))
            if matches!(error.code, MISSING_CLIENT_CAPABILITY | HEADER_MISMATCH) =>
        {
            Err(format!("the server refused wick: {}", error.message))
        }
        Err(Failure::Rpc(_) | Failure::TimedOut(_)) => initialize(connection, deadline),
        Err(Failure::Closed(reason)) => Err(reason),
        Err(Failure::Cancelled) => Err("cancelled".into()),
    }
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

fn initialize(connection: &Connection, deadline: Instant) -> Result<Era, String> {
    let params = json!({
        "protocolVersion": LEGACY_VERSIONS[0],
        "capabilities": {},
        "clientInfo": client_info(),
    });
    let result = connection
        .request("initialize", params, left(deadline)?, None)
        .map_err(|failure| match failure {
            Failure::Rpc(error) => format!("initialize failed: {}", error.message),
            Failure::TimedOut(_) | Failure::Cancelled => "no answer to initialize".into(),
            Failure::Closed(reason) => reason,
        })?;
    let version = result["protocolVersion"].as_str().unwrap_or_default();
    if !LEGACY_VERSIONS.contains(&version) {
        return Err(mismatch(&[version]));
    }
    connection.notify("notifications/initialized", json!({}));
    Ok(Era::Legacy(version.to_owned()))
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
