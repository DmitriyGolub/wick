use serde_json::json;
use wick_wire::ContentBlock;

use super::*;

#[test]
fn compaction_replaces_history_with_the_summary_and_keeps_the_tool_list() {
    let (address, server) = fake_model(vec![text_reply("Goal: fix calc. Done: removed + 1.")]);
    let mut agent = agent(address, Mode::Ask);
    agent.tools = vec![wick_wire::ToolSpec {
        name: "read".into(),
        description: "read a file".into(),
        parameters: json!({"type": "object"}),
    }];
    agent.history = vec![
        Message::user_text("fix calc"),
        Message::user_text("and test it"),
    ];
    let compaction = agent.compact(0).unwrap();
    assert_eq!(agent.history.len(), 2);
    assert!(compaction.after > 0);
    let Some(ContentBlock::Text { text }) = agent.history[0].content.first() else {
        panic!("no summary")
    };
    assert!(text.ends_with("Goal: fix calc. Done: removed + 1."));
    let requests = server.join().unwrap();
    assert_eq!(requests[0]["tools"][0]["function"]["name"], "read");
}

fn call_and_result(id: &str, path: &str, output: &str) -> [Message; 2] {
    [
        Message {
            role: wick_wire::Role::Assistant,
            content: vec![ContentBlock::ToolCall {
                id: id.into(),
                name: "read".into(),
                arguments: json!({"path": path}),
            }],
        },
        Message {
            role: wick_wire::Role::User,
            content: vec![ContentBlock::ToolResult {
                call_id: id.into(),
                content: vec![ContentBlock::Text {
                    text: output.into(),
                }],
                is_error: false,
            }],
        },
    ]
}

#[test]
fn old_tool_outputs_are_cleared_but_the_last_two_turns_stay_whole() {
    let mut agent = agent("http://unused".into(), Mode::Ask);
    let long = "x".repeat(4000);
    agent.history.push(Message::user_text("first"));
    agent.history.extend(call_and_result("c1", "a.rs", &long));
    agent.history.push(Message::user_text("second"));
    agent.history.extend(call_and_result("c2", "b.rs", &long));
    agent.history.push(Message::user_text("third"));
    agent.history.extend(call_and_result("c3", "c.rs", &long));
    assert_eq!(agent.mask_old_outputs(0, 5000), crate::Masked::default());
    let masked = agent.mask_old_outputs(0, 500);
    assert_eq!((masked.outputs, masked.tokens), (1, 1000));
    let Some(ContentBlock::ToolResult { content, .. }) = agent.history[2].content.first() else {
        panic!("no result")
    };
    assert_eq!(
        content,
        &[ContentBlock::Text {
            text: "[output cleared to save context: read a.rs; call the tool again to see it]"
                .into()
        }]
    );
    assert_eq!(agent.mask_old_outputs(0, 1), crate::Masked::default());
}

#[test]
fn a_long_turn_also_sets_aside_what_old_calls_wrote() {
    let mut agent = agent("http://unused".into(), Mode::Ask);
    let file = "x".repeat(4000);
    agent.history.push(Message::user_text("add the hero"));
    for (index, path) in ["a.ts", "b.ts"].into_iter().enumerate() {
        let mut pair = call_and_result(&format!("w{index}"), path, "created");
        pair[0].content[0] = ContentBlock::ToolCall {
            id: format!("w{index}"),
            name: "write".into(),
            arguments: json!({"path": path, "content": file}),
        };
        agent.history.extend(pair);
    }
    let masked = agent.mask_all_but(1200);
    assert_eq!(masked.outputs, 1);
    let Some(ContentBlock::ToolCall { arguments, .. }) = agent.history[1].content.first() else {
        panic!("no call")
    };
    assert_eq!(arguments["path"], "a.ts");
    assert!(
        arguments["content"]
            .as_str()
            .unwrap()
            .starts_with("[cleared")
    );
    let Some(ContentBlock::ToolCall { arguments, .. }) = agent.history[3].content.first() else {
        panic!("no call")
    };
    assert_eq!(arguments["content"].as_str().unwrap().len(), 4000);
}

#[test]
fn loaded_skills_are_not_cleared() {
    let mut agent = agent("http://unused".into(), Mode::Ask);
    let long = "x".repeat(4000);
    agent.history.push(Message::user_text("first"));
    let mut skill = call_and_result("s1", "", &long);
    if let ContentBlock::ToolCall {
        name, arguments, ..
    } = &mut skill[0].content[0]
    {
        *name = "skill".into();
        *arguments = json!({"name": "pdf"});
    }
    agent.history.extend(skill);
    agent.history.push(Message::user_text("second"));
    agent.history.push(Message::user_text("third"));
    assert_eq!(agent.mask_old_outputs(0, 1), crate::Masked::default());
}

#[test]
fn compaction_keeps_the_newest_turns_word_for_word() {
    let (address, server) = fake_model(vec![text_reply("Summary.")]);
    let mut agent = agent(address, Mode::Ask);
    agent.history.push(Message::user_text("old request"));
    agent
        .history
        .extend(call_and_result("c1", "a.rs", &"y".repeat(4000)));
    agent.history.push(Message::user_text("new request"));
    agent.compact(100).unwrap();
    assert_eq!(agent.history.len(), 3);
    assert_eq!(agent.history[2], Message::user_text("new request"));
    let requests = server.join().unwrap();
    let sent = requests[0]["messages"].to_string();
    assert!(sent.contains(&"y".repeat(4000)) && !sent.contains("new request"));
}

#[test]
fn folding_keeps_words_drops_outputs_and_folds_again_without_loss() {
    let mut agent = agent("http://unused".into(), Mode::Ask);
    agent
        .history
        .push(Message::user_text("use tabs, never spaces"));
    agent
        .history
        .extend(call_and_result("c1", "a.rs", &"z".repeat(4000)));
    agent.history.push(Message {
        role: wick_wire::Role::Assistant,
        content: vec![ContentBlock::Text {
            text: "a.rs uses spaces.".into(),
        }],
    });
    agent.history.push(Message::user_text("now fix b.rs"));
    let folded = agent.fold(30).unwrap();
    assert!(folded.after < folded.before);
    let ContentBlock::Text { text } = &agent.history[0].content[0] else {
        panic!("no record")
    };
    assert!(text.contains("User: use tabs, never spaces"));
    assert!(text.contains("[read a.rs]"));
    assert!(text.contains("You: a.rs uses spaces."));
    assert!(!text.contains("zzzz"));
    assert_eq!(agent.history[2], Message::user_text("now fix b.rs"));

    agent.history.push(Message::user_text("and c.rs"));
    agent.fold(5).unwrap();
    let ContentBlock::Text { text } = &agent.history[0].content[0] else {
        panic!("no record")
    };
    assert!(text.contains("User: use tabs, never spaces") && text.contains("User: now fix b.rs"));
    assert_eq!(text.matches(super::fold::FOLD_HEADER).count(), 1);
}

#[test]
fn a_session_and_its_subagents_share_one_cache_key_where_it_is_taken() {
    let directory = std::env::temp_dir().join(format!("wick-cache-key-{}", std::process::id()));
    let mut agent = agent("https://api.openai.com/v1".into(), Mode::Ask);
    agent.session = crate::session::SessionLog::create(&directory, "s42", json!({})).ok();
    assert_eq!(agent.request(&[], &[])["prompt_cache_key"], "s42");
    agent.subagent = true;
    agent.session = crate::session::SessionLog::create(&directory.join("s42"), "1", json!({})).ok();
    assert_eq!(agent.request(&[], &[])["prompt_cache_key"], "s42");
    agent.target.endpoint.base_url = "http://127.0.0.1:1234/v1".into();
    assert!(agent.request(&[], &[]).get("prompt_cache_key").is_none());
}

#[test]
fn a_resumed_session_sends_the_prompt_it_started_with() {
    use crate::environment::{Environment, system_prompt};
    let directory = std::env::temp_dir().join(format!("wick-resume-facts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let prompt = |date: &str, git: &str| {
        let environment = Environment {
            root: PathBuf::from("/work"),
            operating_system: "macos".into(),
            shell: "zsh".into(),
            date: date.into(),
            git: git.into(),
            files: Vec::new(),
        };
        system_prompt(&environment, "use tabs", "")
    };
    let mut first = agent("http://127.0.0.1:9".into(), Mode::Ask);
    first.system = prompt("2026-12-20", "## main");
    first.session = crate::session::SessionLog::create(&directory, "s1", json!({})).ok();
    first.remember(Message::user_text("hi"), None);
    let started_with = first.system.clone();
    drop(first);
    let mut later = agent("http://127.0.0.1:9".into(), Mode::Ask);
    later.system = prompt("2026-12-21", "## main\n M a.rs");
    later.session = crate::session::SessionLog::create(&directory, "s2", json!({})).ok();
    let saved = crate::session::list(&directory).remove(0);
    crate::session::resume(&mut later, &saved).unwrap();
    assert_eq!(later.system, started_with);
    std::fs::remove_dir_all(directory).unwrap();
}
