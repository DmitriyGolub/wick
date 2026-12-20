use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use serde_json::json;

use super::*;

/// A server that answers one request with `response`, a whole HTTP response.
fn fake_server(response: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            if line == "\r\n" {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let mut stream = stream;
        stream.write_all(response.as_bytes()).unwrap();
    });
    address
}

fn failure(status: &str, headers: &str, body: &str) -> WireError {
    let address = fake_server(format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n{headers}\r\n{body}",
        body.len()
    ));
    let endpoint = Endpoint {
        provider: "hub".into(),
        base_url: address,
        api_key: Some("key".into()),
        idle_timeout: Duration::from_secs(5),
    };
    let events = Client::new().stream_chat(
        &endpoint,
        json!({"model": "opus", "messages": []}),
        Arc::new(AtomicBool::new(false)),
    );
    match events.recv().unwrap() {
        StreamEvent::Error(error) => error,
        other => panic!("expected an error, got {other:?}"),
    }
}

#[test]
fn a_missing_credit_names_the_provider_and_the_next_step() {
    let error = failure(
        "402 Payment Required",
        "",
        r#"{"error":{"message":"Insufficient credits","code":402}}"#,
    );
    assert_eq!(
        error,
        WireError::Permanent {
            message: "no credit on hub (402: Insufficient credits)".into(),
            hint: "top up the account, or /model picks another provider".into(),
        }
    );
}

#[test]
fn a_rate_limit_carries_the_wait_the_server_asks_for() {
    let error = failure("429 Too Many Requests", "retry-after: 7\r\n", "slow down");
    assert_eq!(
        error,
        WireError::Transient {
            message: "hub is rate limiting (429: slow down)".into(),
            retry_after_ms: Some(7000),
        }
    );
}

#[test]
fn an_unknown_model_points_to_the_model_list() {
    let error = failure(
        "404 Not Found",
        "",
        r#"{"error":{"message":"model: opus","type":"not_found_error"}}"#,
    );
    let WireError::Permanent { message, hint } = error else {
        panic!("a missing model is not worth a retry");
    };
    assert_eq!(message, "model not found on hub: opus (404: model: opus)");
    assert!(hint.starts_with("/model lists the models"));
}
