use serde_json::json;
use wick_wire::Role;

use super::*;
use crate::style::Painter;

fn spec(name: &str, description: &str) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        parameters: json!({}),
    }
}

fn rule(shown: &str, characters: usize) -> RuleFile {
    RuleFile {
        path: shown.into(),
        shown: shown.into(),
        imported: false,
        characters,
    }
}

#[test]
fn the_parts_split_the_prompt_the_tools_and_the_conversation() {
    let system = "x".repeat(400);
    let tools = [
        spec("read", "r"),
        spec("mcp__big__search", &"d".repeat(398)),
    ];
    let history = vec![
        Message::user_text("a".repeat(40)),
        Message {
            role: Role::User,
            content: vec![ContentBlock::ToolResult {
                call_id: "1".into(),
                content: vec![ContentBlock::Text {
                    text: "o".repeat(80),
                }],
                is_error: false,
            }],
        },
    ];
    let parts = parts(
        &system,
        &[rule("AGENTS.md", 200)],
        &"s".repeat(100),
        &tools,
        &history,
    );
    let named: Vec<(&str, usize)> = parts
        .iter()
        .map(|part| (part.name.as_str(), part.tokens))
        .collect();
    assert_eq!(
        named,
        [
            ("system prompt", 25),
            ("rules AGENTS.md", 50),
            ("skills list", 25),
            ("tool specs", 2),
            ("MCP tool specs", 104),
            ("messages", 10),
            ("tool outputs", 20),
        ]
    );
    assert_eq!(
        hint(&parts, &tools).as_deref(),
        Some("MCP tools take 44% · big is the largest; leaving it out of [mcp.servers] frees it")
    );
}

#[test]
fn the_rows_end_with_what_is_free_when_the_window_is_known() {
    let parts = vec![Part {
        name: "messages".into(),
        tokens: 250,
        color: Color::Leaf,
    }];
    let lines = render(Painter::plain(), &parts, Some(1_000), 120);
    assert!(lines[0].contains("~250 of 1.0k · 25% used"), "{}", lines[0]);
    assert_eq!(lines[1].matches('█').count(), 13);
    assert!(lines[3].contains("free") && lines[3].contains("75%"));
    let unknown = render(Painter::plain(), &parts, None, 120);
    assert!(unknown[0].contains("window unknown"));
    assert_eq!(unknown.len(), 3);
}

#[test]
fn every_row_fits_a_narrow_terminal() {
    let parts = vec![
        Part {
            name: "rules ~/.config/wick/AGENTS.md with a long name".into(),
            tokens: 2_500,
            color: Color::Moss,
        },
        Part {
            name: "messages".into(),
            tokens: 250,
            color: Color::Leaf,
        },
    ];
    for width in [40, 60] {
        let lines = render(Painter::plain(), &parts, Some(100_000), width);
        for line in &lines {
            let shown = crate::interactive::screen::visible_width(line);
            assert!(shown < width, "{width}: {line}");
        }
    }
}

#[test]
fn changed_lines_count_the_patch() {
    let patch = "--- a/x\n+++ b/x\n@@\n-old\n+new\n+more\n";
    assert_eq!(changed_lines(patch), "+2 −1 lines in 1 file");
    assert_eq!(changed_lines(""), "none");
}
