//! Failed requests turned into one line that says what happened and what to do next.

use serde_json::Value;

use crate::WireError;

const DETAIL_CHARS: usize = 160;
const CONTEXT_SIGNS: [&str; 11] = [
    "context_length_exceeded",
    "greater than the context length",
    "exceeds the available context size",
    "maximum context length",
    "context length",
    "context window",
    "maximum context",
    "prompt is too long",
    "too many tokens",
    "exceeds the context",
    "reduce the length",
];
const PASSING_SIGNS: [&str; 6] = [
    "server_error",
    "overloaded",
    "rate_limit",
    "timeout",
    "unavailable",
    "internal",
];
/// How every context overflow message starts, so the agent can tell it from other failures.
const TOO_LONG: &str = "the conversation is too long for";
const QUOTA_SIGNS: [&str; 5] = [
    "insufficient_quota",
    "quota",
    "billing",
    "credit",
    "insufficient balance",
];

pub fn transient(message: String, retry_after_ms: Option<u64>) -> WireError {
    WireError::Transient {
        message,
        retry_after_ms,
    }
}

fn permanent(message: String, hint: String) -> WireError {
    WireError::Permanent { message, hint }
}

/// A refused connection means nothing listens there: waiting will not help, so it is not
/// retried, and the message names the address.
pub fn network_error(provider: &str, base_url: &str, error: &ureq::Error) -> WireError {
    let text = error.to_string();
    if text.to_ascii_lowercase().contains("connection refused") {
        return permanent(
            format!("nothing answers at {base_url} ({provider})"),
            "start the model server, or pick another model with /model".into(),
        );
    }
    transient(format!("cannot reach {provider}: {text}"), None)
}

/// `Retry-After` in seconds, or `retry-after-ms` as `OpenAI` sends it.
pub fn retry_after_ms(headers: &ureq::http::HeaderMap) -> Option<u64> {
    let header =
        |name: &str| -> Option<u64> { headers.get(name)?.to_str().ok()?.trim().parse().ok() };
    header("retry-after-ms")
        .or_else(|| header("retry-after").map(|seconds| seconds.saturating_mul(1000)))
}

pub fn status_error(
    status: u16,
    body: &str,
    retry_after_ms: Option<u64>,
    provider: &str,
    model: &str,
) -> WireError {
    let lower = body.to_lowercase();
    let detail = format!("{status}: {}", detail(body));
    let mentions = |signs: &[&str]| signs.iter().any(|sign| lower.contains(sign));
    if (400..500).contains(&status) && mentions(&CONTEXT_SIGNS) {
        return too_long(model, &detail);
    }
    if mentions(&["failed to load model"]) {
        return permanent(
            format!("{provider} could not load {model} ({detail})"),
            "the model may not fit in memory or its engine may not run it; /model picks another"
                .into(),
        );
    }
    match status {
        401 => permanent(
            format!("{provider} refused the key ({detail})"),
            format!("run `wick login {provider}` or set its key"),
        ),
        402 => permanent(
            format!("no credit on {provider} ({detail})"),
            "top up the account, or /model picks another provider".into(),
        ),
        403 => permanent(
            format!("{provider} denied access to {model} ({detail})"),
            "the key may not cover this model; /model lists the ones it can use".into(),
        ),
        404 => permanent(
            format!("model not found on {provider}: {model} ({detail})"),
            "/model lists the models; for a custom provider check base_url".into(),
        ),
        429 if mentions(&QUOTA_SIGNS) => permanent(
            format!("quota used up on {provider} ({detail})"),
            "top up the account or wait for the plan to reset".into(),
        ),
        429 => transient(
            format!("{provider} is rate limiting ({detail})"),
            retry_after_ms,
        ),
        408 | 409 | 500..=599 => transient(
            format!("{provider} is having trouble ({detail})"),
            retry_after_ms,
        ),
        _ => permanent(
            format!("{provider} rejected the request ({detail})"),
            "the request may use a setting this model does not take".into(),
        ),
    }
}

fn too_long(model: &str, detail: &str) -> WireError {
    permanent(
        format!("{TOO_LONG} {model} ({detail})"),
        "/compact frees room, /new starts over".into(),
    )
}

impl WireError {
    /// The provider refused the request because the conversation does not fit its context.
    pub fn is_context_overflow(&self) -> bool {
        matches!(self, WireError::Permanent { message, .. } if message.starts_with(TOO_LONG))
    }
}

/// An error the server sent inside the stream, as `{"error": ...}` (LM Studio, llama.cpp,
/// `OpenAI`, `OpenRouter`) or as `finish_reason: "error"`. It is worth a retry only when the
/// server says it is passing: a 408, 429 or 5xx code, or a server error or rate limit type.
pub fn stream_error(error: &Value) -> WireError {
    let wrapped = serde_json::json!({ "error": error });
    let detail = if error.is_null() {
        "no details".to_owned()
    } else {
        detail(&wrapped.to_string())
    };
    let words = wrapped.to_string().to_lowercase();
    if CONTEXT_SIGNS.iter().any(|sign| words.contains(sign)) {
        return too_long("the model", &detail);
    }
    let code = error["code"]
        .as_u64()
        .or_else(|| error["code"].as_str().and_then(|code| code.parse().ok()));
    let passing = code.is_some_and(|code| matches!(code, 408 | 429 | 500..=599))
        || ["type", "code"].iter().any(|key| {
            error[key].as_str().is_some_and(|kind| {
                PASSING_SIGNS
                    .iter()
                    .any(|sign| kind.to_lowercase().contains(sign))
            })
        });
    let message = format!("the server stopped the reply with an error ({detail})");
    if passing {
        return transient(message, None);
    }
    permanent(
        message,
        "send the prompt again; if it repeats, look at the server's log".into(),
    )
}

/// The server's own words in an error body: `error.message`, `error`, `message` or `detail`.
pub(crate) fn server_words(body: &str) -> Option<String> {
    let value: Value = serde_json::from_str(body).ok()?;
    [
        &value["error"]["message"],
        &value["error"],
        &value["message"],
        &value["detail"],
    ]
    .into_iter()
    .find_map(Value::as_str)
    .map(str::to_owned)
}

/// The server's own words, else the body, on one line.
fn detail(body: &str) -> String {
    let text = server_words(body).unwrap_or_else(|| body.to_owned());
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > DETAIL_CHARS {
        line.chars().take(DETAIL_CHARS - 1).collect::<String>() + "…"
    } else if line.is_empty() {
        "no details".into()
    } else {
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(status: u16, body: &str) -> WireError {
        status_error(status, body, None, "hub", "opus")
    }

    #[test]
    fn tells_rate_limits_from_used_up_quota() {
        assert!(matches!(
            error(429, "slow down"),
            WireError::Transient { .. }
        ));
        assert!(matches!(
            error(429, r#"{"error":{"code":"insufficient_quota"}}"#),
            WireError::Permanent { .. }
        ));
        assert!(matches!(error(503, ""), WireError::Transient { .. }));
        assert!(matches!(
            error(529, "overloaded"),
            WireError::Transient { .. }
        ));
    }

    #[test]
    fn a_long_conversation_asks_for_compact() {
        let WireError::Permanent { message, hint } = error(
            400,
            r#"{"error":{"message":"This model's maximum context length is 128000 tokens","code":"context_length_exceeded"}}"#,
        ) else {
            panic!("a long conversation is not worth a retry");
        };
        assert!(message.starts_with("the conversation is too long for opus (400: This model's"));
        assert!(hint.starts_with("/compact"));
    }

    #[test]
    fn a_refused_key_says_how_to_log_in() {
        let WireError::Permanent { message, hint } = error(
            401,
            r#"{"error":{"message":"Invalid API key format","type":"authentication_error"},"type":"error"}"#,
        ) else {
            panic!("a refused key is not worth a retry");
        };
        assert_eq!(message, "hub refused the key (401: Invalid API key format)");
        assert_eq!(hint, "run `wick login hub` or set its key");
        assert!(detail(&"x".repeat(500)).ends_with('…'));
        assert_eq!(detail("  \n "), "no details");
    }

    #[test]
    fn an_error_inside_the_stream_keeps_the_server_words() {
        let lm_studio = stream_error(&serde_json::json!(
            "Error in iterating prediction stream: ValueError: boom"
        ));
        assert_eq!(
            lm_studio,
            WireError::Permanent {
                message: "the server stopped the reply with an error (Error in iterating prediction stream: ValueError: boom)".into(),
                hint: "send the prompt again; if it repeats, look at the server's log".into(),
            }
        );
        let overloaded =
            stream_error(&serde_json::json!({"code": 502, "message": "upstream died"}));
        assert!(matches!(overloaded, WireError::Transient { .. }));
        let typed = stream_error(&serde_json::json!({"type": "server_error", "message": "x"}));
        assert!(matches!(typed, WireError::Transient { .. }));
        let full = stream_error(
            &serde_json::json!({"message": "the request (5000 tokens) is greater than the context length of 4096"}),
        );
        assert!(full.is_context_overflow());
        assert!(error(400, "maximum context length is 8192 tokens").is_context_overflow());
        assert!(!error(429, "slow down").is_context_overflow());
    }
}
