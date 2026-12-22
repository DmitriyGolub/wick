//! Loop detection, after Gemini CLI's loop detection service. A turn goes round in circles when
//! it repeats a call with the same arguments and gets the same result, when it takes step after
//! step without changing a file or getting any output it has not seen, or when a reply says the
//! same line over and over. The first time, the model is told plainly what repeats; when it
//! goes on, the turn ends and the user is told why.

use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use serde_json::Value;
use wick_wire::{ContentBlock, Message};

use super::draft::PendingCall;

/// Lines shorter than this, such as `}` or `---`, repeat in ordinary text.
const SHORTEST_REPEATED_LINE: usize = 20;
/// How much of a repeated line the notes quote.
const QUOTED_CHARACTERS: usize = 80;
/// Tools whose success counts as progress even when their output was seen before.
const CHANGING_TOOLS: [&str; 2] = ["edit", "write"];
/// Changes in one turn after which a turn without a plan is asked for one: a small model given
/// a big task in one sentence starts everything at once and loses track.
const PLAN_AFTER_CHANGES: usize = 8;
const PLAN_TOOL: &str = "plan";
const PLAN_NOTE: &str = "[wick: this task is big. Before the next change, call `plan` with the parts that are left, then do one part at a time and check it (build, tests) before the next.]";

/// When a turn counts as going round in circles; `[limits]` in the config sets them and 0
/// turns one check off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopLimits {
    /// The same call with the same arguments and the same result this many times in a turn.
    pub repeated_calls: usize,
    /// This many steps in a row that changed no file and brought no output not seen before.
    pub idle_steps: usize,
    /// One line of a reply said this many times; the reply is cut there.
    pub repeated_lines: usize,
}

impl Default for LoopLimits {
    fn default() -> Self {
        Self {
            repeated_calls: 3,
            idle_steps: 15,
            repeated_lines: 10,
        }
    }
}

/// What the guard makes of a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Fine,
    /// A loop seen for the first time: the note goes to the model.
    Warn(String),
    /// The model went on after a warning: the turn ends with this reason.
    Stop(String),
}

/// The loop state of one turn.
#[derive(Debug, Default)]
pub struct LoopGuard {
    limits: LoopLimits,
    calls: HashMap<u64, usize>,
    outputs: HashSet<u64>,
    idle: usize,
    warned: bool,
    changes: usize,
    planned: bool,
}

impl LoopGuard {
    pub fn new(limits: LoopLimits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    /// Looks at one step: the calls of a reply and the message with their results.
    pub fn after_calls(&mut self, calls: &[PendingCall], results: &Message) -> Verdict {
        let mut progress = false;
        let mut repeated = None;
        for (call, (output, is_error)) in calls.iter().zip(result_texts(results)) {
            progress |= self.outputs.insert(fingerprint(&output));
            let key = fingerprint(&(&call.name, canonical(&call.arguments), &output));
            let count = self.calls.entry(key).or_default();
            *count += 1;
            if *count == 1 && !is_error && CHANGING_TOOLS.contains(&call.name.as_str()) {
                progress = true;
                self.warned = false;
                self.changes += 1;
            }
            self.planned |= call.name == PLAN_TOOL;
            if self.limits.repeated_calls > 0 && *count >= self.limits.repeated_calls {
                repeated = Some(repeated_call(&call.name, *count, is_error));
            }
        }
        self.idle = if progress || calls.is_empty() {
            0
        } else {
            self.idle + 1
        };
        if let Some(pattern) = repeated {
            return self.escalate(pattern);
        }
        if self.limits.idle_steps > 0 && self.idle >= self.limits.idle_steps {
            let pattern = format!(
                "the last {} steps changed no file and every output was one seen before",
                self.idle
            );
            self.idle = 0;
            return self.escalate(pattern);
        }
        Verdict::Fine
    }

    /// The note asking for a plan, once, when the turn has made many changes without one.
    pub fn plan_note(&mut self) -> Option<&'static str> {
        if self.planned || self.changes < PLAN_AFTER_CHANGES {
            return None;
        }
        self.planned = true;
        Some(PLAN_NOTE)
    }

    /// A reply was cut because it said `line` again and again.
    pub fn repeated_line(&mut self, line: &str) -> Verdict {
        let quoted: String = line.chars().take(QUOTED_CHARACTERS).collect();
        self.escalate(format!(
            "your reply said the line \"{quoted}\" {} times, so it was cut there",
            self.limits.repeated_lines
        ))
    }

    fn escalate(&mut self, pattern: String) -> Verdict {
        if std::mem::replace(&mut self.warned, true) {
            Verdict::Stop(pattern)
        } else {
            Verdict::Warn(pattern)
        }
    }
}

/// The note the model gets with the results of a step that repeats.
pub fn note_for_model(pattern: &str) -> String {
    format!(
        "[wick: {pattern}. Doing the same again gives the same result. Do not repeat it: read the error or the output above, then change the approach (another command, another file, a smaller edit). If you are stuck, say what blocks you and end your turn.]"
    )
}

/// Adds `note` to the last result of `results`, so it reaches the model with that output.
pub fn add_note(results: &mut Message, note: &str) {
    let last = results
        .content
        .iter_mut()
        .rev()
        .find_map(|block| match block {
            ContentBlock::ToolResult { content, .. } => Some(content),
            _ => None,
        });
    if let Some(content) = last {
        content.push(ContentBlock::Text {
            text: format!("\n\n{note}"),
        });
    }
}

fn repeated_call(name: &str, count: usize, is_error: bool) -> String {
    let result = if is_error { "error" } else { "output" };
    format!(
        "the same `{name}` call with the same arguments ran {count} times and gave the same {result} each time"
    )
}

fn result_texts(results: &Message) -> impl Iterator<Item = (String, bool)> + '_ {
    results.content.iter().filter_map(|block| match block {
        ContentBlock::ToolResult {
            content, is_error, ..
        } => {
            let text = content
                .iter()
                .filter_map(|part| match part {
                    ContentBlock::Text { text } => Some(text.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("\n");
            Some((text, *is_error))
        }
        _ => None,
    })
}

/// The arguments with their keys in one order, so `{"a":1,"b":2}` and `{"b":2,"a":1}` match.
fn canonical(arguments: &str) -> String {
    serde_json::from_str::<Value>(arguments)
        .map_or_else(|_| arguments.trim().to_owned(), |value| value.to_string())
}

fn fingerprint(value: &impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// Counts the whole lines of a streaming reply; says which one reached the limit.
#[derive(Debug, Default)]
pub struct RepeatedLines {
    limit: usize,
    counts: HashMap<String, usize>,
    partial: String,
}

impl RepeatedLines {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    /// Takes the next piece of the reply; `Some` with the line once it is said `limit` times.
    pub fn feed(&mut self, text: &str) -> Option<String> {
        if self.limit == 0 {
            return None;
        }
        self.partial.push_str(text);
        while let Some(end) = self.partial.find('\n') {
            let line: String = self.partial.drain(..=end).collect();
            let line = line.trim();
            if line.chars().count() < SHORTEST_REPEATED_LINE {
                continue;
            }
            let count = self.counts.entry(line.to_owned()).or_default();
            *count += 1;
            if *count >= self.limit {
                return Some(line.to_owned());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests;
