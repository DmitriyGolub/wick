use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde_json::{Value, json};

use super::*;

const WAIT: Duration = Duration::from_secs(5);
const PAIRED: i64 = 7;
const STRANGER: i64 = 9;

/// A Bot API on 127.0.0.1 that records every call and hands out pushed updates.
#[derive(Clone, Default)]
struct FakeTelegram {
    calls: Arc<Mutex<Vec<(String, Value)>>>,
    backlog: Arc<Mutex<Vec<Value>>>,
    batches: Arc<Mutex<VecDeque<Value>>>,
}

impl FakeTelegram {
    fn serve(&self) -> String {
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
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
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
        let body: Value = serde_json::from_slice(&body).unwrap();
        let path = request_line.split_whitespace().nth(1).unwrap().to_owned();
        let method = path.rsplit('/').next().unwrap().to_owned();
        let reply = self.reply(&path, &method, &body);
        self.calls.lock().unwrap().push((method, body));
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
            "getUpdates" => {
                let next = self.batches.lock().unwrap().pop_front();
                next.unwrap_or_else(|| {
                    std::thread::sleep(Duration::from_millis(20));
                    json!([])
                })
            }
            "sendMessage" => json!({"message_id": self.calls.lock().unwrap().len() + 100}),
            _ => json!(true),
        };
        json!({"ok": true, "result": result})
    }

    fn push(&self, updates: Value) {
        self.batches.lock().unwrap().push_back(updates);
    }

    fn calls_to(&self, method: &str) -> Vec<Value> {
        let calls = self.calls.lock().unwrap();
        calls
            .iter()
            .filter(|(name, _)| name == method)
            .map(|(_, body)| body.clone())
            .collect()
    }

    /// The calls to `method`, once `enough` of them have come.
    fn wait_for(&self, method: &str, enough: usize) -> Vec<Value> {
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

fn text(id: i64, chat: i64, text: &str) -> Value {
    json!({"update_id": id, "message": {"message_id": id, "chat": {"id": chat, "type": "private"}, "text": text}})
}

fn press(id: i64, chat: i64, data: &str) -> Value {
    json!({"update_id": id, "callback_query": {"id": format!("query{id}"), "data": data,
        "message": {"message_id": 1, "chat": {"id": chat, "type": "private"}}}})
}

fn launch(fake: &FakeTelegram, token: &str, chat: Option<i64>) -> (Remote, Receiver<Incoming>) {
    let settings = Settings {
        api: fake.serve(),
        token: token.into(),
        chat,
        full_output: false,
        wait_seconds: 0,
    };
    let (sender, receiver) = channel();
    let remote = Remote::start(&settings, move |incoming| sender.send(incoming).is_ok());
    (remote, receiver)
}

fn start(fake: &FakeTelegram, chat: Option<i64>) -> (Remote, Receiver<Incoming>) {
    let (remote, incoming) = launch(fake, "token", chat);
    assert_eq!(
        incoming.recv_timeout(WAIT).unwrap(),
        Incoming::Started {
            bot: "@wick_test_bot".into()
        }
    );
    (remote, incoming)
}

#[test]
fn pairs_the_first_chat_with_the_code_and_ignores_every_other() {
    let fake = FakeTelegram::default();
    let (remote, incoming) = start(&fake, None);
    let code = remote.code.clone().unwrap();
    let wrong = if code == "000000" { "111111" } else { "000000" };
    fake.push(json!([
        text(1, STRANGER, &format!("/pair {wrong}")),
        text(2, STRANGER, "hello"),
        text(3, PAIRED, &format!("/pair@wick_test_bot {code}")),
        text(4, STRANGER, &format!("/pair {code}")),
        text(5, STRANGER, "rm -rf ~"),
        text(6, PAIRED, "fix the tests"),
    ]));
    assert_eq!(
        incoming.recv_timeout(WAIT).unwrap(),
        Incoming::Paired { chat: PAIRED }
    );
    assert_eq!(
        incoming.recv_timeout(WAIT).unwrap(),
        Incoming::Prompt("fix the tests".into())
    );
    std::thread::sleep(Duration::from_millis(300));
    let to_stranger: Vec<String> = fake
        .calls_to("sendMessage")
        .iter()
        .filter(|body| body["chat_id"] == STRANGER)
        .map(|body| body["text"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(to_stranger.len(), 2, "{to_stranger:?}");
    assert_eq!(to_stranger[0], "wrong code");
    assert!(incoming.try_recv().is_err());
}

#[test]
fn too_many_wrong_codes_close_the_pairing() {
    let fake = FakeTelegram::default();
    let (remote, incoming) = start(&fake, None);
    let code = remote.code.clone().unwrap();
    let wrong = if code == "000000" { "111111" } else { "000000" };
    let tries: Vec<Value> = (1..=6)
        .map(|id| text(id, STRANGER, &format!("/pair {wrong}")))
        .chain([text(7, STRANGER, &format!("/pair {code}"))])
        .collect();
    fake.push(json!(tries));
    assert!(matches!(
        incoming.recv_timeout(WAIT).unwrap(),
        Incoming::PairingClosed(_)
    ));
    std::thread::sleep(Duration::from_millis(200));
    assert!(incoming.try_recv().is_err());
}

#[test]
fn messages_sent_before_wick_listened_never_start_a_turn() {
    let fake = FakeTelegram::default();
    *fake.backlog.lock().unwrap() = vec![text(41, PAIRED, "old prompt")];
    let (_remote, incoming) = start(&fake, Some(PAIRED));
    fake.push(json!([text(42, PAIRED, "new prompt")]));
    assert_eq!(
        incoming.recv_timeout(WAIT).unwrap(),
        Incoming::Prompt("new prompt".into())
    );
    let polls = fake.calls_to("getUpdates");
    assert_eq!(polls[0]["offset"], -1);
    assert_eq!(polls[1]["offset"], 42);
}

#[test]
fn commands_reach_the_interface_by_name() {
    let fake = FakeTelegram::default();
    let (_remote, incoming) = start(&fake, Some(PAIRED));
    fake.push(json!([text(1, PAIRED, "/mode@wick_test_bot plan")]));
    assert_eq!(
        incoming.recv_timeout(WAIT).unwrap(),
        Incoming::Command {
            name: "/mode".into(),
            argument: "plan".into()
        }
    );
}

#[test]
fn a_button_answers_the_question_and_the_chat_sees_who_answered() {
    let fake = FakeTelegram::default();
    let (mut remote, incoming) = start(&fake, Some(PAIRED));
    remote.ask("bash", "cargo test");
    let asked = fake.wait_for("sendMessage", 1);
    assert_eq!(asked[0]["text"], "run this?\nbash cargo test");
    let yes = &asked[0]["reply_markup"]["inline_keyboard"][0][0]["callback_data"];
    let yes = yes.as_str().unwrap();
    fake.push(json!([press(1, STRANGER, yes), press(2, PAIRED, yes)]));
    assert_eq!(
        incoming.recv_timeout(WAIT).unwrap(),
        Incoming::Button {
            approval: 1,
            choice: Choice::Yes,
            query: "query2".into()
        }
    );
    remote.settle(&Answer::Yes, Some("query2".into()));
    let answered = fake.wait_for("answerCallbackQuery", 1);
    assert_eq!(answered[0]["callback_query_id"], "query2");
    let edited = fake.wait_for("editMessageText", 1);
    assert_eq!(
        edited[0]["text"],
        "run this?\nbash cargo test\n✓ yes, from the phone"
    );
    assert_eq!(remote.pending, None);
}

#[test]
fn the_terminal_answering_first_takes_the_buttons_away() {
    let fake = FakeTelegram::default();
    let (mut remote, _incoming) = start(&fake, Some(PAIRED));
    remote.ask("edit", "src/main.rs");
    fake.wait_for("sendMessage", 1);
    remote.settle(
        &Answer::No {
            reason: String::new(),
        },
        None,
    );
    let edited = fake.wait_for("editMessageText", 1);
    assert!(
        edited[0]["text"]
            .as_str()
            .unwrap()
            .ends_with("✗ no, in the terminal")
    );
    assert!(edited[0].get("reply_markup").is_none());
}

#[test]
fn a_long_answer_comes_in_escaped_pieces_under_the_limit() {
    let fake = FakeTelegram::default();
    let (mut remote, _incoming) = start(&fake, Some(PAIRED));
    remote.text("thinking out loud before a tool");
    remote.tool_started();
    remote.tool_done("bash", "cargo test", "secret output", false);
    remote.text("<b>a & b</b>\n");
    remote.text(&"word ".repeat(2000));
    remote.turn_end(None);
    let words = |sent: &[Value]| {
        sent.iter()
            .map(|body| {
                body["text"]
                    .as_str()
                    .unwrap_or_default()
                    .matches("word")
                    .count()
            })
            .sum::<usize>()
    };
    let started = Instant::now();
    let mut sent = fake.wait_for("sendMessage", 4);
    while words(&sent) < 2000 && started.elapsed() < WAIT {
        std::thread::sleep(Duration::from_millis(10));
        sent = fake.calls_to("sendMessage");
    }
    assert_eq!(sent[0]["text"], "✓ bash cargo test");
    assert_eq!(sent[1]["parse_mode"], "HTML");
    assert!(
        sent[1]["text"]
            .as_str()
            .unwrap()
            .starts_with("&lt;b&gt;a &amp; b&lt;/b&gt;")
    );
    for body in &sent[1..] {
        let shown = body["text"]
            .as_str()
            .unwrap()
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&");
        assert!(shown.encode_utf16().count() <= text::MESSAGE_LIMIT);
    }
    let all: String = sent
        .iter()
        .map(|body| body["text"].as_str().unwrap())
        .collect();
    assert!(!all.contains("secret output") && !all.contains("thinking out loud"));
    assert_eq!(all.matches("word").count(), 2000);
}

#[test]
fn tool_lines_gather_in_one_message() {
    let fake = FakeTelegram::default();
    let (remote, _incoming) = start(&fake, Some(PAIRED));
    for file in ["a.rs", "b.rs", "c.rs"] {
        remote.tool_done("read", file, "", false);
    }
    let sent = fake.wait_for("sendMessage", 1);
    std::thread::sleep(Duration::from_millis(1300));
    let edits = fake.calls_to("editMessageText");
    let last = edits.last().map_or(&sent[0], |edit| edit);
    assert_eq!(last["text"], "✓ read a.rs\n✓ read b.rs\n✓ read c.rs");
    assert_eq!(fake.calls_to("sendMessage").len(), 1);
}

#[test]
fn a_refused_token_stops_with_a_hint() {
    let fake = FakeTelegram::default();
    let (_remote, incoming) = launch(&fake, "bad", None);
    let Incoming::Failed(message) = incoming.recv_timeout(WAIT).unwrap() else {
        panic!("expected a failure");
    };
    assert!(message.contains("wick login telegram"));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(fake.calls_to("getUpdates"), Vec::<Value>::new());
}
