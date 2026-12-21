use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use wick_wire::{Message, Role};

use super::{agent, fake_model, text_reply};
use crate::permissions::Mode;

#[test]
fn a_side_question_sees_the_conversation_and_leaves_it_as_it_was() {
    let (address, server) = fake_model(vec![text_reply("You asked about parsing.")]);
    let mut agent = agent(address, Mode::Ask);
    agent.history = vec![
        Message::user_text("where is parsing?"),
        Message {
            role: Role::Assistant,
            content: vec![wick_wire::ContentBlock::Text {
                text: "In src/parse.rs.".into(),
            }],
        },
    ];
    let request = agent.side_question("what did I ask?", Arc::new(AtomicBool::new(false)));
    let (answer, _) = request.ask().unwrap();
    assert_eq!(answer, "You asked about parsing.");
    assert_eq!(agent.history.len(), 2);
    let bodies = server.join().unwrap();
    let messages = bodies[0]["messages"].as_array().unwrap();
    let last = messages.last().unwrap()["content"].as_str().unwrap();
    assert!(last.starts_with("[wick: a side question") && last.ends_with("what did I ask?"));
    assert!(
        messages
            .iter()
            .any(|message| message["content"] == "where is parsing?")
    );
    agent.add_exchange("[wick: a workflow ran]", "## Step\n\nfound it");
    assert_eq!(agent.history.len(), 4);
    assert_eq!(agent.history[3].role, Role::Assistant);
}
