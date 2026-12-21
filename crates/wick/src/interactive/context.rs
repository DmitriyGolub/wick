//! `/context`: what fills the context window, part by part; `/usage` (also `/cost`, `/stats`):
//! what the session used and cost.

use wick_agent::rules::RuleFile;
use wick_wire::{ContentBlock, Message, ToolSpec};

use super::Interface;
use crate::render::thousands;
use crate::style::Color;

const BAR_WIDTH: usize = 50;
const NAME_WIDTH: usize = 28;
/// Characters per token when no tokenizer is at hand.
const CHARACTERS_PER_TOKEN: usize = 4;
/// What one image costs, roughly, in tokens.
const IMAGE_TOKENS: usize = 1_000;
/// A part over this share of the used context gets a hint.
const LARGE_SHARE: usize = 25;
const MCP_PREFIX: &str = "mcp__";

/// One part of the context and its estimated tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Part {
    name: String,
    tokens: usize,
    color: Color,
}

fn tokens(characters: usize) -> usize {
    characters.div_ceil(CHARACTERS_PER_TOKEN)
}

pub fn show(interface: &mut Interface) {
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let config = crate::config::load_or_default();
    let sources = crate::setup::rule_sources(&config, &crate::paths::Paths::detect());
    let rules = wick_agent::rules::rule_files(&interface.root, &sources);
    let catalog = interface.services.skills.catalog();
    let agent = &session.agent;
    let parts = parts(
        &agent.system,
        &rules,
        &catalog,
        &agent.tools,
        &agent.history,
    );
    let window = interface
        .model
        .window
        .and_then(|window| usize::try_from(window).ok());
    let width = super::screen::terminal_width();
    let lines = render(interface.painter, &parts, window, width);
    let hint = hint(&parts, &agent.tools);
    for line in lines {
        interface.finished.push(line);
    }
    if let Some(hint) = hint {
        interface.say(&hint);
    }
    interface.finished.push(String::new());
}

fn parts(
    system: &str,
    rules: &[RuleFile],
    catalog: &str,
    tools: &[ToolSpec],
    history: &[Message],
) -> Vec<Part> {
    let rule_characters: usize = rules.iter().map(|file| file.characters).sum();
    let base = system
        .chars()
        .count()
        .saturating_sub(rule_characters + catalog.chars().count());
    let mut parts = vec![part("system prompt", base, Color::Stem)];
    parts.extend(rules.iter().map(|file| {
        part(
            &format!("rules {}", file.shown),
            file.characters,
            Color::Moss,
        )
    }));
    parts.push(part("skills list", catalog.chars().count(), Color::Moss));
    let size = |tool: &ToolSpec| {
        tool.name.len() + tool.description.len() + tool.parameters.to_string().len()
    };
    let (mcp, own): (Vec<&ToolSpec>, Vec<&ToolSpec>) = tools
        .iter()
        .partition(|tool| tool.name.starts_with(MCP_PREFIX));
    parts.push(part(
        "tool specs",
        own.into_iter().map(size).sum(),
        Color::Amber,
    ));
    parts.push(part(
        "MCP tool specs",
        mcp.into_iter().map(size).sum(),
        Color::Flame,
    ));
    let (messages, outputs) = history_tokens(history);
    parts.push(Part {
        name: "messages".into(),
        tokens: messages,
        color: Color::Leaf,
    });
    parts.push(Part {
        name: "tool outputs".into(),
        tokens: outputs,
        color: Color::Rose,
    });
    parts.retain(|part| part.tokens > 0);
    parts
}

fn part(name: &str, characters: usize, color: Color) -> Part {
    Part {
        name: name.to_owned(),
        tokens: tokens(characters),
        color,
    }
}

/// The tokens of the conversation's words and calls, and of what the tools answered.
fn history_tokens(history: &[Message]) -> (usize, usize) {
    let mut messages = 0;
    let mut outputs = 0;
    for message in history {
        for block in &message.content {
            match block {
                ContentBlock::ToolResult { content, .. } => {
                    outputs += content.iter().map(block_tokens).sum::<usize>();
                }
                other => messages += block_tokens(other),
            }
        }
    }
    (messages, outputs)
}

fn block_tokens(block: &ContentBlock) -> usize {
    match block {
        ContentBlock::Text { text } | ContentBlock::Thinking { text, .. } => {
            tokens(text.chars().count())
        }
        ContentBlock::Image { .. } => IMAGE_TOKENS,
        ContentBlock::ToolCall {
            name, arguments, ..
        } => tokens(name.len() + arguments.to_string().len()),
        ContentBlock::ToolResult { content, .. } => content.iter().map(block_tokens).sum(),
    }
}

/// The heading, the bar and a row per part, each within `width` columns.
fn render(
    painter: crate::style::Painter,
    parts: &[Part],
    window: Option<usize>,
    width: usize,
) -> Vec<String> {
    let bar_width = BAR_WIDTH.min(width.saturating_sub(3)).max(10);
    let name_width = NAME_WIDTH.min(width.saturating_sub(19)).max(8);
    let used: usize = parts.iter().map(|part| part.tokens).sum();
    let whole = window.filter(|window| *window > 0).unwrap_or(used).max(1);
    let share = |tokens: usize| tokens * 100 / whole;
    let heading = match window.filter(|window| *window > 0) {
        Some(window) => format!(
            "context ~{} of {} · {}% used · counted as characters / 4",
            thousands(used as u64),
            thousands(window as u64),
            share(used)
        ),
        None => format!(
            "context ~{} · window unknown · counted as characters / 4",
            thousands(used as u64)
        ),
    };
    let mut bar = String::new();
    let mut filled = 0;
    for part in parts {
        let cells = (part.tokens * bar_width)
            .div_ceil(whole)
            .min(bar_width - filled);
        bar.push_str(&painter.paint(part.color, &"█".repeat(cells)));
        filled += cells;
    }
    bar.push_str(&painter.paint(Color::Dim, &"░".repeat(bar_width - filled)));
    let mut lines: Vec<String> = crate::text::wrapped(&heading, width.saturating_sub(3))
        .iter()
        .map(|row| format!("  {}", painter.paint(Color::Dim, row)))
        .collect();
    lines.push(format!("  {bar}"));
    let mut rows: Vec<(String, usize, Color)> = parts
        .iter()
        .map(|part| (part.name.clone(), part.tokens, part.color))
        .collect();
    if let Some(window) = window.filter(|window| *window > used) {
        rows.push(("free".into(), window - used, Color::Dim));
    }
    for (name, tokens, color) in rows {
        let name = crate::text::cut(&name, name_width);
        let amount = format!("~{}", thousands(tokens as u64));
        let text = format!("{name:<name_width$}{amount:>8}{:>5}%", share(tokens));
        lines.push(format!(
            "  {} {}",
            painter.paint(color, "■"),
            painter.paint(Color::Dim, &text)
        ));
    }
    lines
}

/// One suggestion when a part takes much of the used context.
fn hint(parts: &[Part], tools: &[ToolSpec]) -> Option<String> {
    let used: usize = parts.iter().map(|part| part.tokens).sum::<usize>().max(1);
    let large = |name: &str| {
        parts
            .iter()
            .find(|part| part.name == name)
            .map(|part| part.tokens * 100 / used)
            .filter(|share| *share >= LARGE_SHARE)
    };
    if let Some(share) = large("MCP tool specs") {
        let server = largest_server(tools).unwrap_or_default();
        return Some(format!(
            "MCP tools take {share}% · {server} is the largest; leaving it out of [mcp.servers] frees it"
        ));
    }
    if let Some(share) = large("tool outputs") {
        return Some(format!(
            "tool outputs take {share}% · /compact folds older turns"
        ));
    }
    None
}

/// The MCP server whose tool specs are the largest, from names like `mcp__server__tool`.
fn largest_server(tools: &[ToolSpec]) -> Option<String> {
    let mut sizes: Vec<(String, usize)> = Vec::new();
    for tool in tools {
        let Some(rest) = tool.name.strip_prefix(MCP_PREFIX) else {
            continue;
        };
        let server = rest.split("__").next().unwrap_or(rest).to_owned();
        let size = tool.description.len() + tool.parameters.to_string().len();
        match sizes.iter_mut().find(|(name, _)| *name == server) {
            Some((_, total)) => *total += size,
            None => sizes.push((server, size)),
        }
    }
    sizes
        .into_iter()
        .max_by_key(|(_, size)| *size)
        .map(|(name, _)| name)
}

/// `/usage`: tokens, cache and cost, with turns, time and the lines this conversation changed.
pub fn usage(interface: &mut Interface) {
    let usage = interface.meter.usage;
    let cost = interface.meter.spend.label().unwrap_or_else(|| {
        if interface.meter.spend.unpriced {
            "unknown: no price for this model".into()
        } else {
            "nothing yet".into()
        }
    });
    let minutes = interface.meter.opened.elapsed().as_secs() / 60;
    let changed = interface.session.as_ref().map_or_else(
        || "busy".to_owned(),
        |session| {
            session
                .checkpoints
                .session_diff()
                .map_or_else(|| "none".to_owned(), |patch| changed_lines(&patch))
        },
    );
    let lines = [
        format!("tokens   {}", crate::render::in_out(usage)),
        if usage.cache_read > 0 {
            format!(
                "cache    {:.0}% of input read from the cache",
                usage.cache_hit_rate() * 100.0
            )
        } else {
            "cache    the server reported no cached tokens".to_owned()
        },
        format!("cost     {cost}"),
        format!(
            "requests {}",
            interface
                .meter
                .requests
                .summary((usage.cache_read > 0).then(|| usage.cache_hit_rate()))
                .unwrap_or_else(|| "none yet".to_owned())
        ),
        format!("turns    {}", interface.turn.count),
        format!("time     {minutes} min"),
        format!("changed  {changed}"),
    ];
    let spent = super::spending::usage_lines(interface);
    for line in lines.into_iter().chain(spent) {
        interface.say(&line);
    }
    interface.finished.push(String::new());
}

/// `+12 −3 lines in 2 files` from a unified diff.
fn changed_lines(patch: &str) -> String {
    let mut added = 0;
    let mut removed = 0;
    let mut files = 0;
    for line in patch.lines() {
        if line.starts_with("+++") {
            files += 1;
        } else if line.starts_with('+') {
            added += 1;
        } else if line.starts_with('-') && !line.starts_with("---") {
            removed += 1;
        }
    }
    if files == 0 {
        return "none".into();
    }
    let noun = if files == 1 { "file" } else { "files" };
    format!("+{added} −{removed} lines in {files} {noun}")
}

#[cfg(test)]
mod tests;
