use super::*;
use crate::sse::read_events;
use crate::{StopReason, StreamEvent, Usage};

fn decode_fixture(sse: &str) -> Vec<StreamEvent> {
    let mut decoder = ChunkDecoder::default();
    let mut events = Vec::new();
    read_events(sse.as_bytes(), |data| {
        events.extend(decoder.decode(&serde_json::from_str(data).unwrap()));
        true
    })
    .unwrap();
    events.extend(decoder.finish());
    events
}

#[test]
fn decodes_llama_server_tool_call_stream() {
    let events = decode_fixture(include_str!("../../tests/fixtures/llama_tool_call.sse"));
    assert_eq!(
        events,
        [
            StreamEvent::ThinkingDelta("check the file".into()),
            StreamEvent::TextDelta("Reading.".into()),
            StreamEvent::ToolCallStart {
                id: "c1".into(),
                name: "read".into()
            },
            StreamEvent::ToolCallDelta {
                id: "c1".into(),
                arguments: "{\"path\":".into()
            },
            StreamEvent::ToolCallDelta {
                id: "c1".into(),
                arguments: "\"a.rs\"}".into()
            },
            StreamEvent::Usage(Usage {
                input: 80,
                output: 12,
                cache_read: 20,
                cache_write: 0,
                cost_micros: 0
            }),
            StreamEvent::ToolCallEnd { id: "c1".into() },
            StreamEvent::Done {
                stop: StopReason::ToolUse
            },
        ]
    );
}

#[test]
fn tool_results_become_tool_role_messages() {
    let messages = [
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::ToolCall {
                id: "c1".into(),
                name: "read".into(),
                arguments: json!({"path": "a.rs"}),
            }],
        },
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                call_id: "c1".into(),
                content: vec![ContentBlock::Text {
                    text: "fn a() {}".into(),
                }],
                is_error: false,
            }],
        },
    ];
    let body = request_body(&ChatRequest {
        model: "m",
        system: "sys",
        messages: &messages,
        tools: &[],
        max_tokens: None,
        blobs: Some(std::path::Path::new("/nowhere")),
        cache_breakpoints: false,
        effort: None,
        replay_reasoning: false,
        cache_key: None,
    });
    let wire = body["messages"].as_array().unwrap();
    assert_eq!(wire[0]["role"], "system");
    assert_eq!(
        wire[1]["tool_calls"][0]["function"]["arguments"],
        "{\"path\":\"a.rs\"}"
    );
    assert_eq!(
        wire[2],
        json!({"role": "tool", "tool_call_id": "c1", "content": "fn a() {}"})
    );
    assert!(body.get("tools").is_none());
}

#[test]
fn images_go_inline_as_data_urls_after_the_text() {
    let blobs = std::env::temp_dir().join(format!("wick-blobs-{}", std::process::id()));
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::write(blobs.join("pic"), b"png").unwrap();
    let messages = vec![Message {
        role: Role::User,
        content: vec![
            ContentBlock::Text {
                text: "what is this? [Image #1]".into(),
            },
            ContentBlock::Image {
                media_type: "image/png".into(),
                data: crate::BlobRef("pic".into()),
            },
        ],
    }];
    let body = request_body(&ChatRequest {
        model: "m",
        system: "sys",
        messages: &messages,
        tools: &[],
        max_tokens: None,
        blobs: Some(&blobs),
        cache_breakpoints: false,
        effort: None,
        replay_reasoning: false,
        cache_key: None,
    });
    assert_eq!(
        body["messages"][1]["content"],
        json!([
            {"type": "text", "text": "what is this? [Image #1]"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,cG5n"}}
        ])
    );
    std::fs::remove_dir_all(blobs).unwrap();
}

#[test]
fn think_tags_in_content_become_thinking_even_when_split_across_chunks() {
    let mut decoder = ChunkDecoder::default();
    let mut events = Vec::new();
    for piece in ["<thi", "nk>plan it</th", "ink>\n\nDone.", " <"] {
        events.extend(decoder.decode(&json!({"choices": [{"delta": {"content": piece}}]})));
    }
    assert_eq!(
        events,
        [
            StreamEvent::ThinkingDelta("plan it".into()),
            StreamEvent::TextDelta("\n\nDone.".into()),
            StreamEvent::TextDelta(" ".into()),
        ]
    );
    assert_eq!(decoder.finish()[0], StreamEvent::TextDelta("<".into()));
}

#[test]
fn a_model_without_images_gets_a_note_in_their_place() {
    let message = Message {
        role: Role::User,
        content: vec![
            ContentBlock::Text {
                text: "what is this? ".into(),
            },
            ContentBlock::Image {
                media_type: "image/png".into(),
                data: BlobRef("aa.png".into()),
            },
        ],
    };
    let wire = wire_messages(&message, None, false);
    assert_eq!(
        wire[0]["content"],
        "what is this? [an image was here; this model does not take images]"
    );
}

#[test]
fn images_from_tool_results_follow_the_tool_messages() {
    let blobs = std::env::temp_dir().join(format!("wick-tool-blobs-{}", std::process::id()));
    std::fs::create_dir_all(&blobs).unwrap();
    std::fs::write(blobs.join("shot"), b"png").unwrap();
    let message = Message {
        role: Role::User,
        content: vec![ContentBlock::ToolResult {
            call_id: "call_1".into(),
            content: vec![
                ContentBlock::Text {
                    text: "screenshot".into(),
                },
                ContentBlock::Image {
                    media_type: "image/png".into(),
                    data: BlobRef("shot".into()),
                },
            ],
            is_error: false,
        }],
    };
    let wire = wire_messages(&message, Some(&blobs), false);
    assert_eq!(wire[0]["role"], "tool");
    assert_eq!(
        wire[0]["content"],
        "screenshot\n[the image follows in the next message]"
    );
    assert_eq!(
        wire[1]["content"],
        json!([
            {"type": "text", "text": "[images the tools returned]"},
            {"type": "image_url", "image_url": {"url": "data:image/png;base64,cG5n"}}
        ])
    );
    let without = wire_messages(&message, None, false);
    assert_eq!(without.len(), 1);
    assert!(
        without[0]["content"]
            .as_str()
            .unwrap()
            .ends_with("this model does not take images]")
    );
    std::fs::remove_dir_all(blobs).unwrap();
}

#[test]
fn changing_the_effort_keeps_the_messages_byte_for_byte() {
    let messages = [Message::user_text("fix the test")];
    let body = |effort| {
        request_body(&ChatRequest {
            model: "m",
            system: "sys",
            messages: &messages,
            tools: &[],
            max_tokens: None,
            blobs: None,
            cache_breakpoints: true,
            effort,
            replay_reasoning: false,
            cache_key: None,
        })
    };
    let low = body(Some((Effort::Low, ReasoningField::OpenRouter)));
    let high = body(Some((Effort::High, ReasoningField::OpenRouter)));
    let unset = body(None);
    assert_eq!(low["reasoning"]["effort"], "low");
    assert_eq!(high["reasoning"]["effort"], "high");
    assert_eq!(low["messages"].to_string(), high["messages"].to_string());
    assert_eq!(low["messages"].to_string(), unset["messages"].to_string());
}

#[test]
fn llama_timings_fill_what_usage_leaves_out() {
    let mut decoder = ChunkDecoder::default();
    let chunk = serde_json::json!({
        "choices": [],
        "usage": {"prompt_tokens": 900, "completion_tokens": 5},
        "timings": {"cache_n": 850, "prompt_n": 50, "predicted_n": 5}
    });
    assert_eq!(
        decoder.decode(&chunk),
        [StreamEvent::Usage(Usage {
            input: 50,
            output: 5,
            cache_read: 850,
            ..Usage::default()
        })]
    );
    let alone = serde_json::json!({"choices": [], "timings": {"cache_n": 10, "prompt_n": 4, "predicted_n": 2}});
    assert_eq!(
        decoder.decode(&alone),
        [StreamEvent::Usage(Usage {
            input: 4,
            output: 2,
            cache_read: 10,
            ..Usage::default()
        })]
    );
}

#[test]
fn thinking_goes_back_only_to_templates_that_read_it() {
    let messages = [
        Message::user_text("hi"),
        Message {
            role: Role::Assistant,
            content: vec![
                ContentBlock::Thinking {
                    text: "plan it".into(),
                    signature: None,
                },
                ContentBlock::Text {
                    text: "Hello.".into(),
                },
            ],
        },
        Message {
            role: Role::Assistant,
            content: vec![ContentBlock::Thinking {
                text: "only thought".into(),
                signature: None,
            }],
        },
    ];
    let body = |replay_reasoning| {
        request_body(&ChatRequest {
            model: "m",
            system: "sys",
            messages: &messages,
            tools: &[],
            max_tokens: None,
            blobs: None,
            cache_breakpoints: false,
            effort: None,
            replay_reasoning,
            cache_key: None,
        })
    };
    let local = body(true);
    assert_eq!(
        local["messages"][2],
        json!({"role": "assistant", "content": "Hello.", "reasoning_content": "plan it"})
    );
    assert_eq!(
        local["messages"][3],
        json!({"role": "assistant", "content": "", "reasoning_content": "only thought"})
    );
    let cloud = body(false);
    assert_eq!(
        cloud["messages"][2],
        json!({"role": "assistant", "content": "Hello."})
    );
    assert_eq!(cloud["messages"].as_array().unwrap().len(), 3);
}
