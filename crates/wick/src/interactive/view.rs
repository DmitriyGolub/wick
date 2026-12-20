//! The live area under the conversation, and the `/` commands.

use unicode_width::UnicodeWidthChar;

use super::Interface;
use super::screen::{Live, terminal_width};
use crate::render;
use crate::style::Color;

const PROMPT: &str = "❯ ";
const RULE: &str = "─";

pub fn live(interface: &Interface) -> Live {
    let painter = interface.painter;
    let mut lines = Vec::new();
    if let Some(thinking) = &interface.thinking {
        let last = thinking
            .tail
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let room = terminal_width().saturating_sub(4);
        let start = last.chars().count().saturating_sub(room);
        let shown: String = last.chars().skip(start).collect();
        lines.push(format!(
            "{} {}",
            painter.paint(Color::Dim, render::THOUGHT_MARK),
            painter.italic(Color::Dim, &shown)
        ));
    }
    if !interface.partial.is_empty() {
        let prefix = if interface.in_answer {
            "  ".to_owned()
        } else {
            format!("{} ", painter.paint(Color::Leaf, render::ANSWER_MARK))
        };
        lines.push(prefix + &interface.partial);
    }
    if let Some((name, summary)) = &interface.running_tool {
        lines.push(render::tool_line(painter, name, summary));
    }
    if let Some(status) = status_line(interface) {
        lines.extend(status.split('\n').map(str::to_owned));
    }
    let width = terminal_width();
    if let Some(news) = &interface.update {
        let pad = width.saturating_sub(news.chars().count() + 2);
        lines.push(format!(
            "{}{}",
            " ".repeat(pad),
            painter.paint(Color::Amber, news)
        ));
    }
    let rule = painter.paint(Color::Stem, &RULE.repeat(width.saturating_sub(1)));
    lines.push(rule.clone());
    let cursor_row = lines.len();
    let (input, cursor_column) = input_line(interface);
    lines.push(format!("{}{input}", painter.paint(Color::Moss, PROMPT)));
    lines.push(rule);
    lines.push(footer(interface));
    Live {
        lines,
        cursor_row,
        cursor_column,
    }
}

fn status_line(interface: &Interface) -> Option<String> {
    let painter = interface.painter;
    let waiting = |text: &str| {
        format!(
            "{} {}",
            painter.paint(Color::Amber, render::WAITING_MARK),
            painter.paint(Color::Amber, text)
        )
    };
    if interface.confirm.is_some() {
        return Some(format!(
            "{}   {}",
            waiting("undo this?"),
            painter.paint(Color::Dim, "y yes · any other key no")
        ));
    }
    if let Some(approval) = &interface.approval {
        let call = render::tool_line(painter, &approval.tool, &approval.summary);
        let question = if approval.asking_reason {
            waiting("why not? Enter sends it to the model · Esc stops the turn")
        } else {
            format!(
                "{}   {}",
                waiting("run this?"),
                painter.paint(Color::Dim, "y yes · a always · n no, say why · esc stop")
            )
        };
        return Some(format!("{call}\n{question}"));
    }
    super::status::working_lines(interface)
}

/// The input text, scrolled so the cursor stays visible, and the cursor column.
fn input_line(interface: &Interface) -> (String, usize) {
    let characters: Vec<char> = interface
        .editor
        .text()
        .chars()
        .map(|character| if character == '\n' { '↵' } else { character })
        .collect();
    let cursor = interface.editor.cursor();
    let room = terminal_width().saturating_sub(PROMPT.chars().count() + 2);
    let mut start = 0;
    while width_of(&characters[start..cursor]) > room {
        start += 1;
    }
    let shown: String = characters[start..].iter().collect();
    let column = PROMPT.chars().count() + width_of(&characters[start..cursor]);
    (shown, column)
}

fn width_of(characters: &[char]) -> usize {
    characters
        .iter()
        .map(|character| character.width().unwrap_or(0))
        .sum()
}

fn footer(interface: &Interface) -> String {
    let tokens = interface.usage.input + interface.usage.cache_read + interface.usage.output;
    let minutes = interface.opened.elapsed().as_secs() / 60;
    let text = format!(
        "  {} · ctx {} · {} tok · {minutes}m · {}",
        interface.model,
        render::thousands(interface.context),
        render::thousands(tokens),
        interface.mode
    );
    interface.painter.paint(Color::Dim, &text)
}
