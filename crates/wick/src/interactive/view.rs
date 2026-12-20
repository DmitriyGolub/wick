//! The live area under the conversation, and the `/` commands.

use unicode_width::UnicodeWidthChar;

use super::Interface;
use super::screen::{Live, terminal_width};
use crate::render;
use crate::style::Color;

const SPROUT: [&str; 13] = [
    "⡀", "⡄", "⡆", "⡇", "⣇", "⣧", "⣷", "⣿", "⣾", "⣶", "⣦", "⣤", "⣀",
];
const SPROUT_CYCLE_MS: u128 = 1600;
const PROMPT: &str = "❯ ";
const HELP: [&str; 7] = [
    "Enter sends · Shift+Enter or Ctrl+J new line · ↑ ↓ history",
    "Esc stops the turn · Ctrl+C clears the input, then quits",
    "/new      start a new conversation",
    "/status   model, mode, tokens and the session file",
    "/help     this list",
    "/quit     leave (Ctrl+D also works)",
    "",
];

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
    if let Some(status) = status_line(interface) {
        lines.extend(status.split('\n').map(str::to_owned));
    }
    let cursor_row = lines.len();
    let (input, cursor_column) = input_line(interface);
    lines.push(format!("{}{input}", painter.paint(Color::Moss, PROMPT)));
    lines.push(footer(interface));
    if let Some(news) = &interface.update {
        lines.push(format!("  {}", painter.paint(Color::Amber, news)));
    }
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
    let started = interface.turn_started?;
    let elapsed = started.elapsed();
    let frame = (elapsed.as_millis() % SPROUT_CYCLE_MS) * SPROUT.len() as u128 / SPROUT_CYCLE_MS;
    let sprout = SPROUT[usize::try_from(frame).unwrap_or(0)];
    Some(format!(
        "{} {}",
        painter.paint(Color::Leaf, sprout),
        painter.paint(
            Color::Dim,
            &format!(
                "{} {}s · esc to stop",
                if interface.thinking.is_some() {
                    "thinking"
                } else {
                    "working"
                },
                elapsed.as_secs()
            )
        )
    ))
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

pub fn command(interface: &mut Interface, line: &str) {
    let name = line.split_whitespace().next().unwrap_or_default();
    let painter = interface.painter;
    let say = |text: &str| format!("  {}", painter.paint(Color::Dim, text));
    match name {
        "/quit" | "/exit" | "/q" => interface.quit = true,
        "/help" => interface.finished.extend(HELP.iter().map(|line| say(line))),
        "/new" => match interface.session.as_mut() {
            Some(session) => {
                crate::run::restart(&mut session.agent);
                interface.usage = wick_wire::Usage::default();
                interface.context = 0;
                interface
                    .finished
                    .extend([say("new conversation"), String::new()]);
            }
            None => interface.finished.push(say("wait for the turn to end")),
        },
        "/status" => {
            let session = interface
                .session
                .as_ref()
                .and_then(|session| session.agent.session.as_ref())
                .map_or_else(|| "busy".to_owned(), |log| log.path.display().to_string());
            let lines = [
                format!("model    {}", interface.model),
                format!("mode     {}", interface.mode),
                format!(
                    "tokens   {} in · {} out",
                    render::thousands(interface.usage.input + interface.usage.cache_read),
                    render::thousands(interface.usage.output)
                ),
                format!("session  {session}"),
                String::new(),
            ];
            interface
                .finished
                .extend(lines.iter().map(|line| say(line)));
        }
        other => interface
            .finished
            .push(say(&format!("unknown command {other}; /help lists them"))),
    }
}
