use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::json;

use super::super::tests::{agent, text_reply};
use super::*;
use crate::bus::{AgentEvent, Answer};
use crate::permissions::Mode;

const TOOL_TIME: Duration = Duration::from_millis(300);
const STREAM_PAUSE: Duration = Duration::from_millis(400);

/// A model server whose replies come in parts with a pause between them, as a slow model
/// streams; the requests it got come back at the end.
fn paced_model(replies: Vec<Vec<String>>) -> (String, std::thread::JoinHandle<Vec<Value>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let mut requests = Vec::new();
        for parts in replies {
            let (mut stream, _) = listener.accept().unwrap();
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
            requests.push(serde_json::from_slice(&body).unwrap());
            write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n"
            )
            .unwrap();
            for (index, part) in parts.iter().enumerate() {
                if index > 0 {
                    std::thread::sleep(STREAM_PAUSE);
                }
                stream.write_all(part.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        }
        requests
    });
    (address, server)
}

fn chunk(value: &Value) -> String {
    format!("data: {value}\n\n")
}

fn call(index: usize, name: &str, arguments: &str) -> String {
    chunk(
        &json!({"choices": [{"delta": {"tool_calls": [{"index": index, "id": format!("c{index}"), "function": {"name": name, "arguments": arguments}}]}}]}),
    )
}

fn end_of_calls() -> String {
    chunk(&json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]})) + "data: [DONE]\n\n"
}

/// Reads take `TOOL_TIME`; every start is recorded with its path.
#[derive(Default)]
struct SlowReader {
    starts: Mutex<Vec<(String, Instant)>>,
}

impl ToolRunner for SlowReader {
    fn run(&self, _name: &str, arguments: &Value) -> ToolReply {
        let path = arguments["path"].as_str().unwrap_or_default().to_owned();
        self.starts
            .lock()
            .unwrap()
            .push((path.clone(), Instant::now()));
        std::thread::sleep(TOOL_TIME);
        ToolReply::text(format!("contents of {path}"), false)
    }
}

struct ThreadedHost {
    reader: Arc<SlowReader>,
    alone: Vec<String>,
}

impl Host for ThreadedHost {
    fn event(&mut self, _event: AgentEvent) {}

    fn approve(&mut self, _tool: &str, _arguments: &Value, _summary: &str) -> Answer {
        Answer::Yes
    }

    fn run_tool(&mut self, name: &str, _arguments: &Value) -> ToolReply {
        self.alone.push(name.to_owned());
        ToolReply::text("edited", false)
    }

    fn reader(&self) -> Option<Arc<dyn ToolRunner>> {
        Some(Arc::clone(&self.reader) as Arc<dyn ToolRunner>)
    }
}

fn host() -> ThreadedHost {
    ThreadedHost {
        reader: Arc::new(SlowReader::default()),
        alone: Vec::new(),
    }
}

fn tool_results(request: &Value) -> Vec<String> {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["content"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn reads_in_one_reply_run_at_once_and_keep_their_order() {
    let calls = (0..3)
        .map(|index| call(index, "read", &format!("{{\"path\":\"{index}.rs\"}}")))
        .collect::<String>();
    let (address, server) = paced_model(vec![
        vec![calls + &end_of_calls()],
        vec![text_reply("done")],
    ]);
    let mut agent = agent(address, Mode::Ask);
    let mut host = host();
    let started = Instant::now();
    agent.run_turn("read three files", &mut host);
    let elapsed = started.elapsed();
    let requests = server.join().unwrap();
    assert_eq!(
        tool_results(&requests[1]),
        ["contents of 0.rs", "contents of 1.rs", "contents of 2.rs"]
    );
    assert!(elapsed < TOOL_TIME * 2, "three reads took {elapsed:?}");
}

#[test]
fn a_read_starts_while_the_reply_still_streams() {
    let (address, server) = paced_model(vec![
        vec![call(0, "read", "{\"path\":\"a.rs\"}"), end_of_calls()],
        vec![text_reply("done")],
    ]);
    let mut agent = agent(address, Mode::Ask);
    let mut host = host();
    let started = Instant::now();
    agent.run_turn("read a.rs", &mut host);
    let elapsed = started.elapsed();
    let requests = server.join().unwrap();
    let starts = host.reader.starts.lock().unwrap();
    assert_eq!(starts.len(), 1, "the early result was used, not run again");
    assert!(starts[0].1 - started < STREAM_PAUSE);
    assert_eq!(tool_results(&requests[1]), ["contents of a.rs"]);
    assert!(elapsed < STREAM_PAUSE + TOOL_TIME, "turn took {elapsed:?}");
}

#[test]
fn an_early_read_is_dropped_when_the_final_arguments_differ() {
    let (address, server) = paced_model(vec![
        vec![
            call(0, "read", "{\"path\":\"a.rs\"}"),
            chunk(
                &json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": "}"}}]}}]}),
            ),
            end_of_calls(),
        ],
        vec![text_reply("done")],
    ]);
    let mut agent = agent(address, Mode::Ask);
    let mut host = host();
    agent.run_turn("read a.rs", &mut host);
    let requests = server.join().unwrap();
    assert_eq!(host.reader.starts.lock().unwrap().len(), 1);
    assert!(tool_results(&requests[1])[0].contains("not valid JSON"));
}

#[test]
fn a_read_after_an_edit_in_the_same_reply_runs_again_after_the_edit() {
    let calls = call(0, "edit", "{\"path\":\"a.rs\",\"old\":\"x\",\"new\":\"y\"}")
        + &call(1, "read", "{\"path\":\"a.rs\"}");
    let (address, server) =
        paced_model(vec![vec![calls, end_of_calls()], vec![text_reply("done")]]);
    let mut agent = agent(address, Mode::Ask);
    let mut host = host();
    agent.run_turn("edit then read", &mut host);
    let requests = server.join().unwrap();
    assert_eq!(host.alone, ["edit"]);
    assert_eq!(host.reader.starts.lock().unwrap().len(), 2);
    assert_eq!(tool_results(&requests[1]), ["edited", "contents of a.rs"]);
}
