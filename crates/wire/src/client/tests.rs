use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use serde_json::json;

use std::sync::atomic::AtomicUsize;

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

/// Answers every request after a pause and records the most requests it held at once.
fn slow_server(requests: usize) -> (String, Arc<AtomicUsize>) {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (running, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let peak = Arc::clone(&most);
    std::thread::spawn(move || {
        for stream in listener.incoming().take(requests) {
            let (running, most) = (Arc::clone(&running), Arc::clone(&most));
            std::thread::spawn(move || {
                let mut stream = stream.unwrap();
                let now = running.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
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
                reader.read_exact(&mut vec![0; length]).unwrap();
                std::thread::sleep(Duration::from_millis(80));
                running.fetch_sub(1, Ordering::SeqCst);
                write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\ndata: [DONE]\n\n").unwrap();
            });
        }
    });
    (address, peak)
}

#[test]
fn a_local_server_with_one_slot_gets_one_request_at_a_time() {
    let (address, most) = slow_server(3);
    let client = Client::new();
    client.gate().set_limit(Some(1));
    let endpoint = Endpoint {
        provider: String::new(),
        base_url: address,
        api_key: None,
        idle_timeout: Duration::from_secs(5),
    };
    let streams: Vec<_> = (0..3)
        .map(|_| {
            client
                .clone()
                .stream_chat(&endpoint, Value::Null, Arc::new(AtomicBool::new(false)))
        })
        .collect();
    for stream in streams {
        assert!(
            stream
                .iter()
                .any(|event| matches!(event, StreamEvent::Done { .. }))
        );
    }
    assert_eq!(most.load(Ordering::SeqCst), 1);
}

fn streamed(body: &str) -> Vec<StreamEvent> {
    let address = fake_server(format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n{body}"
    ));
    let endpoint = Endpoint {
        provider: "lmstudio".into(),
        base_url: address,
        api_key: None,
        idle_timeout: Duration::from_secs(5),
    };
    Client::new()
        .stream_chat(
            &endpoint,
            json!({"model": "qwen", "messages": []}),
            Arc::new(AtomicBool::new(false)),
        )
        .iter()
        .collect()
}

#[test]
fn an_error_inside_the_stream_ends_it_with_that_error() {
    let events = streamed(concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
        "data: {\"error\":{\"message\":\"Error in iterating prediction stream: boom\"}}\n\n",
        "data: [DONE]\n\n",
    ));
    assert_eq!(events[0], StreamEvent::TextDelta("Hel".into()));
    let [StreamEvent::Error(WireError::Permanent { message, .. })] = &events[1..] else {
        panic!("expected one error after the text, got {events:?}");
    };
    assert!(message.contains("Error in iterating prediction stream: boom"));
}

#[test]
fn a_stream_cut_before_its_end_is_an_error() {
    let events = streamed("data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n");
    assert_eq!(
        events.last(),
        Some(&StreamEvent::Error(WireError::Transient {
            message: "the server closed the stream before the reply ended".into(),
            retry_after_ms: None,
        }))
    );
    let finished = streamed(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"},\"finish_reason\":\"stop\"}]}\n\n",
    );
    assert_eq!(
        finished.last(),
        Some(&StreamEvent::Done {
            stop: StopReason::EndTurn
        })
    );
}
