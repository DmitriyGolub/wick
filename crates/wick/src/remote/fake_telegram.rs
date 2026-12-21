//! A Bot API on 127.0.0.1 for tests: it records every call with its time and hands out pushed
//! updates.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Default)]
pub struct FakeTelegram {
    pub calls: Arc<Mutex<Vec<(String, Value, Instant)>>>,
    pub backlog: Arc<Mutex<Vec<Value>>>,
    batches: Arc<Mutex<VecDeque<Value>>>,
    pub refuse_drafts: Arc<AtomicBool>,
    pub taken_over: Arc<AtomicBool>,
}

impl FakeTelegram {
    pub fn serve(&self) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let fake = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let fake = fake.clone();
                std::thread::spawn(move || fake.answer(stream));
            }
        });
        address
    }

    fn answer(&self, mut stream: TcpStream) {
        let received = Instant::now();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        let mut length = 0;
        let mut multipart = false;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let lower = line.to_lowercase();
            if let Some(value) = lower.strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            multipart |= lower.starts_with("content-type: multipart/form-data");
            if line == "\r\n" {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let body: Value = if multipart {
            json!({"multipart": String::from_utf8_lossy(&body)})
        } else {
            serde_json::from_slice(&body).unwrap()
        };
        let path = request_line.split_whitespace().nth(1).unwrap().to_owned();
        let method = path.rsplit('/').next().unwrap().to_owned();
        let reply = self.reply(&path, &method, &body);
        self.calls.lock().unwrap().push((method, body, received));
        let text = reply.to_string();
        write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        )
        .unwrap();
    }

    fn reply(&self, path: &str, method: &str, body: &Value) -> Value {
        if path.starts_with("/botbad/") {
            return json!({"ok": false, "error_code": 401, "description": "Unauthorized"});
        }
        let result = match method {
            "getMe" => json!({"id": 1, "is_bot": true, "username": "wick_test_bot"}),
            "getUpdates" if body["offset"] == -1 => json!(*self.backlog.lock().unwrap()),
            "getUpdates" if self.taken_over.load(Ordering::Relaxed) => {
                return json!({"ok": false, "error_code": 409,
                    "description": "Conflict: terminated by other getUpdates request"});
            }
            "getUpdates" => {
                let next = self.batches.lock().unwrap().pop_front();
                next.unwrap_or_else(|| {
                    std::thread::sleep(Duration::from_millis(20));
                    json!([])
                })
            }
            "sendMessageDraft" if self.refuse_drafts.load(Ordering::Relaxed) => {
                return json!({"ok": false, "error_code": 400,
                    "description": "Bad Request: method is not available"});
            }
            "sendMessage" | "sendDocument" => {
                json!({"message_id": self.calls.lock().unwrap().len() + 100})
            }
            _ => json!(true),
        };
        json!({"ok": true, "result": result})
    }

    pub fn push(&self, updates: Value) {
        self.batches.lock().unwrap().push_back(updates);
    }

    pub fn calls_to(&self, method: &str) -> Vec<Value> {
        let calls = self.calls.lock().unwrap();
        calls
            .iter()
            .filter(|(name, ..)| name == method)
            .map(|(_, body, _)| body.clone())
            .collect()
    }

    /// When each call to any of `methods` came.
    pub fn times_of(&self, methods: &[&str]) -> Vec<Instant> {
        let calls = self.calls.lock().unwrap();
        calls
            .iter()
            .filter(|(name, ..)| methods.contains(&name.as_str()))
            .map(|(.., time)| *time)
            .collect()
    }

    /// The calls to `method`, once `enough` of them have come.
    pub fn wait_for(&self, method: &str, enough: usize) -> Vec<Value> {
        let started = Instant::now();
        while started.elapsed() < WAIT {
            let calls = self.calls_to(method);
            if calls.len() >= enough {
                return calls;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("{method} was called {} times", self.calls_to(method).len());
    }
}

pub fn text(id: i64, chat: i64, text: &str) -> Value {
    json!({"update_id": id, "message": {"message_id": id, "chat": {"id": chat, "type": "private"}, "text": text}})
}

pub fn press(id: i64, chat: i64, data: &str) -> Value {
    json!({"update_id": id, "callback_query": {"id": format!("query{id}"), "data": data,
        "message": {"message_id": 1, "chat": {"id": chat, "type": "private"}}}})
}
