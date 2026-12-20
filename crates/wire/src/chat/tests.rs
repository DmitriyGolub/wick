use super::*;
use crate::sse::read_events;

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
                cache_write: 0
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
        blobs: std::path::Path::new("/nowhere"),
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
        blobs: &blobs,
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
