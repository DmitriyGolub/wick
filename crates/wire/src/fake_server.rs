//! A local HTTP server for tests: it answers a list of requests in order, or each path with a
//! fixed response, and hands back what it was asked. Other crates reach it through the
//! `fake-server` feature, from their tests only.

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde_json::Value;

/// One request as the server saw it.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub request_line: String,
    /// Header lines in lowercase.
    pub headers: Vec<String>,
    pub body: Vec<u8>,
}

impl Seen {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    /// The requested path without its query.
    pub fn path(&self) -> &str {
        let target = self.request_line.split_whitespace().nth(1).unwrap_or("/");
        target.split('?').next().unwrap_or(target)
    }
}

/// One response. Its body may come in parts with a pause between them, as a model streams.
#[derive(Debug, Clone)]
pub struct Response {
    status: u16,
    headers: Vec<(String, String)>,
    parts: Vec<Vec<u8>>,
    pause: Duration,
}

impl Response {
    pub fn new(status: u16, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), content_type.into())],
            parts: vec![body.into()],
            pause: Duration::ZERO,
        }
    }

    pub fn json(status: u16, body: &Value) -> Self {
        Self::new(status, "application/json", body.to_string())
    }

    /// A stream of server-sent events, such as a chat completion.
    pub fn events(body: impl Into<Vec<u8>>) -> Self {
        Self::new(200, "text/event-stream", body)
    }

    /// A stream of events sent in `parts`, with `pause` between them.
    pub fn paced(parts: Vec<String>, pause: Duration) -> Self {
        Self {
            parts: parts.into_iter().map(String::into_bytes).collect(),
            pause,
            ..Self::events(Vec::new())
        }
    }

    /// Adds a header, or replaces the one of that name.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: &str) -> Self {
        self.headers.retain(|(present, _)| present != name);
        self.headers.push((name.into(), value.into()));
        self
    }

    fn write(&self, stream: &mut TcpStream) -> std::io::Result<()> {
        let length: usize = self.parts.iter().map(Vec::len).sum();
        let mut head = format!(
            "HTTP/1.1 {} X\r\ncontent-length: {length}\r\nconnection: close\r\n",
            self.status
        );
        for (name, value) in &self.headers {
            let _ = write!(head, "{name}: {value}\r\n");
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes())?;
        for (index, part) in self.parts.iter().enumerate() {
            if index > 0 {
                std::thread::sleep(self.pause);
            }
            stream.write_all(part)?;
            stream.flush()?;
        }
        Ok(())
    }
}

/// Serves `responses`, one connection each, and returns the requests it got.
pub fn serve(responses: Vec<Response>) -> (String, JoinHandle<Vec<Seen>>) {
    let (listener, address) = listen();
    let server = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for response in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            seen.push(read_request(&stream).unwrap_or_default());
            let _ = response.write(&mut stream);
        }
        seen
    });
    (address, server)
}

/// Answers each listed path with its response and any other with 404 until the test ends. Every
/// request it got is in the returned list.
pub fn routes(routes: Vec<(&'static str, Response)>) -> (String, Arc<Mutex<Vec<Seen>>>) {
    let (listener, address) = listen();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&requests);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                continue;
            };
            let seen = read_request(&stream).unwrap_or_default();
            let response = routes
                .iter()
                .find(|(path, _)| *path == seen.path())
                .map_or_else(
                    || Response::new(404, "text/plain", "missing"),
                    |(_, response)| response.clone(),
                );
            if let Ok(mut log) = log.lock() {
                log.push(seen);
            }
            let _ = response.write(&mut stream);
        }
    });
    (address, requests)
}

#[expect(
    clippy::expect_used,
    reason = "a test server that cannot listen fails its test"
)]
fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a free local port");
    let address = listener
        .local_addr()
        .map_or_else(|_| String::new(), |address| format!("http://{address}"));
    (listener, address)
}

/// Reads one request: its line, its headers and a body of `content-length` bytes.
pub fn read_request(stream: &TcpStream) -> std::io::Result<Seen> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    reader.read_line(&mut request_line)?;
    let mut headers = Vec::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        let lower = line.trim().to_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
        headers.push(lower);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Seen {
        request_line: request_line.trim().to_owned(),
        headers,
        body,
    })
}
