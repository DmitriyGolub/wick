use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;

use serde_json::{Value, json};

use super::fake_telegram::{FakeTelegram, WAIT, press, text};
use super::*;

pub(super) const PAIRED: i64 = 7;
const STRANGER: i64 = 9;

pub(super) fn launch(
    fake: &FakeTelegram,
    token: &str,
    chat: Option<i64>,
) -> (Remote, Receiver<Incoming>) {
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

pub(super) fn start(fake: &FakeTelegram, chat: Option<i64>) -> (Remote, Receiver<Incoming>) {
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
        Incoming::Prompt {
            text: "fix the tests".into(),
            message: 6
        }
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
        Incoming::Prompt {
            text: "new prompt".into(),
            message: 42
        }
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
            argument: "plan".into(),
            message: 1
        }
    );
}

fn question(call: &str) -> Question {
    Question {
        title: "run this command?".into(),
        call: call.into(),
        preview: None,
        file_name: "bash.txt".into(),
        always: true,
    }
}

#[test]
fn a_button_answers_the_question_and_the_chat_sees_who_answered() {
    let fake = FakeTelegram::default();
    let (mut remote, incoming) = start(&fake, Some(PAIRED));
    remote.ask(&question("bash cargo test"));
    let asked = fake.wait_for("sendMessage", 1);
    assert_eq!(
        asked[0]["text"],
        "<b>run this command?</b>\n<code>bash cargo test</code>"
    );
    let yes = &asked[0]["reply_markup"]["inline_keyboard"][0][0]["callback_data"];
    let yes = yes.as_str().unwrap();
    fake.push(json!([press(1, STRANGER, yes), press(2, PAIRED, yes)]));
    assert_eq!(
        incoming.recv_timeout(WAIT).unwrap(),
        Incoming::Button {
            press: Press::Approval {
                approval: 1,
                choice: Choice::Yes
            },
            query: "query2".into()
        }
    );
    remote.settle(&Answer::Yes, Some("query2".into()));
    let answered = fake.wait_for("answerCallbackQuery", 1);
    assert_eq!(answered[0]["callback_query_id"], "query2");
    let edited = fake.wait_for("editMessageText", 1);
    assert_eq!(
        edited[0]["text"],
        "<b>run this command?</b>\n<code>bash cargo test</code>\n<i>✓ yes, from the phone</i>"
    );
    assert!(edited[0].get("reply_markup").is_none());
    assert_eq!(remote.pending, None);
}

#[test]
fn the_terminal_answering_first_takes_the_buttons_away() {
    let fake = FakeTelegram::default();
    let (mut remote, _incoming) = start(&fake, Some(PAIRED));
    remote.ask(&question("edit src/main.rs"));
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
            .ends_with("<i>✗ no, in the terminal</i>")
    );
    assert!(edited[0].get("reply_markup").is_none());
    assert_eq!(fake.calls_to("answerCallbackQuery"), Vec::<Value>::new());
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

#[test]
fn a_saved_chat_reconnects_without_a_code_and_lists_the_commands() {
    let fake = FakeTelegram::default();
    let (remote, _incoming) = start(&fake, Some(PAIRED));
    assert_eq!(remote.code, None);
    let commands = fake.wait_for("setMyCommands", 1);
    let names: Vec<&str> = commands[0]["commands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|command| command["command"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "status", "stop", "mode", "model", "new", "undo", "unpair", "help"
        ]
    );
}

#[test]
fn another_wick_taking_the_bot_over_stops_this_one_with_a_reason() {
    let fake = FakeTelegram::default();
    let (_remote, incoming) = start(&fake, Some(PAIRED));
    fake.taken_over.store(true, Ordering::Relaxed);
    let Incoming::Failed(message) = incoming.recv_timeout(WAIT).unwrap() else {
        panic!("expected a failure");
    };
    assert!(message.contains("another wick took over"), "{message}");
}
