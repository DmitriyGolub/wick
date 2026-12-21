//! Calls that only look around, such as reads, searches, listings and commands that only read,
//! gathered into one block with a short line per call and no output, as Codex's "Explored".
//! The block grows in the live area and goes to the scrollback once other work comes.

use super::Interface;
use crate::render;
use crate::style::{Color, Painter};

const FIRST_BRANCH: &str = "╰╴ ";
const NEXT_BRANCH: &str = "   ";

/// One call: what it did and to what, `List` and `~/Downloads`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub verb: &'static str,
    pub target: String,
}

/// The calls gathered since the last other work.
#[derive(Debug, Default)]
pub struct Exploring {
    pub steps: Vec<Step>,
    pub calls: usize,
    pub failed: usize,
}

/// The steps a call stands for when it only looks around; `None` for other work.
pub fn steps(name: &str, summary: &str) -> Option<Vec<Step>> {
    let step = |verb, target: &str| Step {
        verb,
        target: target.to_owned(),
    };
    match name {
        "read" => Some(vec![step("Read", summary)]),
        "grep" => Some(vec![step("Search", summary)]),
        "glob" => Some(vec![step("Find", summary)]),
        "bash" if !summary.contains("  (") && !summary.contains(" … (") => {
            wick_agent::permissions::command_reads_only(summary).then(|| command_steps(summary))
        }
        _ => None,
    }
}

/// A step for each part of a command that only reads, `cd` left out.
fn command_steps(command: &str) -> Vec<Step> {
    command
        .split(['|', ';', '&'])
        .map(str::trim)
        .filter(|part| !part.is_empty() && *part != "cd" && !part.starts_with("cd "))
        .map(command_step)
        .collect()
}

fn command_step(part: &str) -> Step {
    let words: Vec<&str> = part.split_whitespace().collect();
    let operands: Vec<&str> = words
        .iter()
        .skip(1)
        .filter(|word| !word.starts_with('-'))
        .map(|word| word.trim_matches(['\'', '"']))
        .collect();
    let joined = |default: &str| {
        if operands.is_empty() {
            default.to_owned()
        } else {
            operands.join(" ")
        }
    };
    let (verb, target) = match words.first().copied().unwrap_or_default() {
        "ls" => ("List", joined(".")),
        "find" => ("Find", joined(".")),
        "cat" | "head" | "tail" => ("Read", joined("input")),
        "rg" | "grep" => match operands.as_slice() {
            [pattern] => ("Search", (*pattern).to_owned()),
            [pattern, rest @ ..] => ("Search", format!("{pattern} in {}", rest.join(" "))),
            [] => ("Search", part.to_owned()),
        },
        _ => ("Run", part.to_owned()),
    };
    Step { verb, target }
}

/// The steps as lines, one per verb in a row: `Read a.rs, b.rs`.
fn merged(steps: &[Step]) -> Vec<String> {
    let mut lines: Vec<(&str, Vec<&str>)> = Vec::new();
    for step in steps {
        match lines.last_mut() {
            Some((verb, targets)) if *verb == step.verb => targets.push(&step.target),
            _ => lines.push((step.verb, vec![&step.target])),
        }
    }
    lines
        .into_iter()
        .map(|(verb, targets)| format!("{verb} {}", targets.join(", ")))
        .collect()
}

fn counted(count: usize, failed: usize) -> String {
    let calls = if count == 1 {
        "1 call".to_owned()
    } else {
        format!("{count} calls")
    };
    if failed > 0 {
        format!("{calls} · {failed} failed")
    } else {
        calls
    }
}

/// The finished block: a header and a line per verb, each within `width`.
pub fn block_lines(painter: Painter, exploring: &Exploring, width: usize) -> Vec<String> {
    let header = format!(
        "{} {}",
        painter.paint(Color::Moss, "explored"),
        painter.paint(
            Color::Dim,
            &format!("{} · ctrl+o", counted(exploring.calls, exploring.failed))
        )
    );
    let mut lines = vec![render::stem(painter, &header)];
    for (index, line) in merged(&exploring.steps).iter().enumerate() {
        let branch = if index == 0 {
            FIRST_BRANCH
        } else {
            NEXT_BRANCH
        };
        let line = format!(
            "{}{}",
            painter.paint(Color::Stem, branch),
            painter.paint(Color::Dim, line)
        );
        lines.push(super::screen::fit(&render::stem(painter, &line), width));
    }
    lines
}

/// The one live line while the block grows: the newest step and the count so far.
pub fn live_line(painter: Painter, exploring: &Exploring, now: Option<&Step>) -> String {
    let newest = now.or(exploring.steps.last());
    let doing = newest.map_or_else(String::new, |step| format!("{} {}", step.verb, step.target));
    let count = exploring.calls + usize::from(now.is_some());
    render::stem(
        painter,
        &format!(
            "{} {doing} {}",
            painter.paint(Color::Moss, "exploring"),
            painter.paint(
                Color::Dim,
                &format!("· {}", counted(count, exploring.failed))
            )
        ),
    )
}

impl Interface {
    /// Writes the gathered block to the scrollback, if there is one.
    pub(super) fn flush_explored(&mut self) {
        if self.stream.exploring.steps.is_empty() {
            return;
        }
        let exploring = std::mem::take(&mut self.stream.exploring);
        self.separate(super::Block::Work);
        let width = super::screen::terminal_width();
        self.finished
            .extend(block_lines(self.painter, &exploring, width));
    }

    /// Adds a finished call to the block; false when it is other work.
    pub(super) fn explored(&mut self, name: &str, summary: &str, is_error: bool) -> bool {
        if self.hints.subagent {
            return false;
        }
        let Some(steps) = steps(name, summary) else {
            return false;
        };
        self.stream.exploring.steps.extend(steps);
        self.stream.exploring.calls += 1;
        self.stream.exploring.failed += usize::from(is_error);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(name: &str, summary: &str) -> Option<Vec<String>> {
        steps(name, summary).map(|steps| merged(&steps))
    }

    #[test]
    fn reading_commands_become_short_steps() {
        assert_eq!(
            shown("bash", "ls -la ~/Downloads").unwrap(),
            ["List ~/Downloads"]
        );
        assert_eq!(
            shown("bash", "cd /tmp && ls | grep -i arial").unwrap(),
            ["List .", "Search arial"]
        );
        assert_eq!(
            shown("bash", "rg -n todo src").unwrap(),
            ["Search todo in src"]
        );
        assert_eq!(shown("bash", "git status").unwrap(), ["Run git status"]);
        assert_eq!(shown("read", "src/main.rs").unwrap(), ["Read src/main.rs"]);
    }

    #[test]
    fn work_that_changes_things_is_not_exploring() {
        assert!(shown("bash", "rm -rf build").is_none());
        assert!(shown("bash", "ls > files.txt").is_none());
        assert!(shown("bash", "ls  (in the background)").is_none());
        assert!(shown("edit", "a.rs").is_none());
    }

    #[test]
    fn seven_calls_fit_in_a_few_rows() {
        let mut exploring = Exploring::default();
        for (name, summary) in [
            ("bash", "pwd; ls -la"),
            ("bash", "ls ~/Downloads"),
            ("bash", "ls /Applications"),
            ("bash", "ls /opt/homebrew/bin"),
            ("bash", "ls /System/Library/Fonts | grep -i arial"),
            ("read", "src/main.rs"),
            ("read", "Cargo.toml"),
        ] {
            exploring.steps.extend(steps(name, summary).unwrap());
            exploring.calls += 1;
        }
        let lines: Vec<String> = block_lines(Painter::plain(), &exploring, 200)
            .into_iter()
            .map(|line| line.replace("\x1b[0m", ""))
            .collect();
        assert_eq!(lines[0], "│ explored 7 calls · ctrl+o");
        assert_eq!(lines[1], "│ ╰╴ Run pwd");
        assert!(lines[2].starts_with("│    List ., ~/Downloads, /Applications"));
        assert_eq!(lines.len(), 5);
    }
}
