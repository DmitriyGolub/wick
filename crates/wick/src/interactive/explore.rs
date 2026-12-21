//! Calls that only look around, such as reads, searches, listings and commands that only read,
//! gathered into one block with a short line per call and no output, as Codex's "Explored".
//! The block grows in the live area and goes to the scrollback once other work comes.

use super::Interface;
use crate::render;
use crate::style::{Color, Painter};

/// A call that looks around this long shows how long it runs.
const SHOW_TIME_AFTER: std::time::Duration = std::time::Duration::from_secs(3);
/// And this long, how to stop it or let it run on.
const BACKGROUND_AFTER: std::time::Duration = std::time::Duration::from_secs(30);
const FIRST_BRANCH: &str = "⎿ ";
const NEXT_BRANCH: &str = "  ";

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
        "glob" if summary.contains(" in ") => Some(vec![step("Find", summary)]),
        "glob" => Some(vec![step("Find", &format!("{summary} in ."))]),
        "skill" => Some(vec![step("Load skill", summary)]),
        "browser" => {
            crate::browser::looking_step(summary).map(|(verb, target)| vec![step(verb, &target)])
        }
        "bash" if !summary.contains("  (") && !summary.contains(" … (") => {
            wick_agent::permissions::command_reads_only(summary).then(|| command_steps(summary))
        }
        _ => None,
    }
}

/// Programs whose part of a command says nothing about what was looked at.
const SILENT: [&str; 5] = ["cd", "echo", "printf", "true", ":"];
/// Programs that read a file when one is named and the pipe before them otherwise.
const FILTERS: [&str; 6] = ["cat", "head", "tail", "wc", "sort", "uniq"];
/// Options of `grep` and `rg` whose value is the next word, not a pattern or a path.
const SEARCH_VALUES: [&str; 13] = [
    "-e",
    "-f",
    "-A",
    "-B",
    "-C",
    "-m",
    "-g",
    "-t",
    "--include",
    "--exclude",
    "--exclude-dir",
    "--glob",
    "--type",
];

/// A step for each part of a command that looks at something: `cd`, `echo`, redirections and
/// filters of a pipe left out. The parts and words are split as the permission check splits
/// them, so quotes and escapes never show.
fn command_steps(command: &str) -> Vec<Step> {
    wick_agent::permissions::command_parts(command)
        .unwrap_or_default()
        .iter()
        .filter_map(|part| command_step(part))
        .collect()
}

fn command_step(part: &str) -> Option<Step> {
    let words: Vec<String> = wick_agent::permissions::shell_words(part)
        .into_iter()
        .map(|word| word.trim_start_matches('<').to_owned())
        .filter(|word| !word.is_empty())
        .collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let program = *words.first()?;
    if SILENT.contains(&program) || (FILTERS.contains(&program) && !names_a_file(&words)) {
        return None;
    }
    let operands: Vec<&str> = words
        .iter()
        .skip(1)
        .copied()
        .filter(|word| !word.starts_with('-'))
        .collect();
    let joined = |default: &str| {
        if operands.is_empty() {
            default.to_owned()
        } else {
            operands.join(", ")
        }
    };
    let (verb, target) = match program {
        "ls" => ("List", joined(".")),
        "find" => ("Find", found(&words[1..])),
        "cat" | "head" | "tail" => ("Read", joined("input")),
        "rg" | "grep" => ("Search", searched(&words[1..])),
        _ => ("Run", words.join(" ")),
    };
    Some(Step { verb, target })
}

/// What `find` looked for and where: `*.rs in src`, or the folders alone.
fn found(words: &[&str]) -> String {
    let folders: Vec<&str> = words
        .iter()
        .copied()
        .take_while(|word| !word.starts_with('-'))
        .collect();
    let folders = if folders.is_empty() {
        ".".to_owned()
    } else {
        folders.join(", ")
    };
    let name = words
        .windows(2)
        .find(|pair| matches!(pair[0], "-name" | "-iname" | "-path"))
        .map(|pair| pair[1]);
    match name {
        Some(name) => format!("{name} in {folders}"),
        None => folders,
    }
}

/// The pattern once, in quotes, and where it was looked for: `"a|b" in src`.
fn searched(words: &[&str]) -> String {
    let mut pattern = None;
    let mut places = Vec::new();
    let mut value_of = None;
    for word in words {
        if let Some(option) = value_of.take() {
            if option == "-e" {
                pattern.get_or_insert(*word);
            }
        } else if SEARCH_VALUES.contains(word) {
            value_of = Some(*word);
        } else if !word.starts_with('-') {
            match pattern {
                None => pattern = Some(*word),
                Some(_) => places.push(*word),
            }
        }
    }
    let pattern = format!("\"{}\"", pattern.unwrap_or_default().replace("\\|", "|"));
    if places.is_empty() {
        pattern
    } else {
        format!("{pattern} in {}", places.join(", "))
    }
}

/// Whether a filter such as `head -n 5 notes.txt` names a file; the number after `-n` does not
/// count.
fn names_a_file(words: &[&str]) -> bool {
    let mut after_option = false;
    words.iter().skip(1).any(|word| {
        let option_value = std::mem::take(&mut after_option);
        if word.starts_with('-') {
            after_option = matches!(*word, "-n" | "-c");
            return false;
        }
        !option_value
    })
}

/// The steps as lines, one per verb in the order verbs first came: `Read a.rs, b.rs`.
fn merged(steps: &[Step]) -> Vec<String> {
    let mut lines: Vec<(&str, Vec<&str>)> = Vec::new();
    for step in steps {
        match lines.iter_mut().find(|(verb, _)| *verb == step.verb) {
            Some((_, targets)) if targets.contains(&step.target.as_str()) => {}
            Some((_, targets)) => targets.push(&step.target),
            None => lines.push((step.verb, vec![&step.target])),
        }
    }
    lines
        .into_iter()
        .map(|(verb, targets)| format!("{verb} {}", targets.join(", ")))
        .collect()
}

/// `3 calls · 1 failed`; one call is not counted, since its rows may be several.
fn counted(count: usize, failed: usize) -> String {
    let mut parts = Vec::new();
    if count > 1 {
        parts.push(crate::text::counted(count, "call"));
    }
    if failed > 0 {
        parts.push(format!("{failed} failed"));
    }
    parts.push("ctrl+o".to_owned());
    parts.join(" · ")
}

/// The finished block: a header and a line per verb, each within `width`.
pub fn block_lines(painter: Painter, exploring: &Exploring, width: usize) -> Vec<String> {
    let header = format!(
        "{} {}",
        painter.paint(Color::Moss, "explored"),
        painter.paint(Color::Dim, &counted(exploring.calls, exploring.failed))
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
        lines.push(crate::text::fit(&render::stem(painter, &line), width));
    }
    lines
}

/// The one live line while the block grows: the newest step and the count so far.
pub fn live_line(
    painter: Painter,
    exploring: &Exploring,
    now: Option<(&Step, std::time::Duration)>,
) -> String {
    let newest = now.map(|(step, _)| step).or(exploring.steps.last());
    let doing = newest.map_or_else(String::new, |step| format!("{} {}", step.verb, step.target));
    let count = exploring.calls + usize::from(now.is_some());
    let mut details = vec![crate::text::counted(count, "call")];
    if let Some((_, running)) = now.filter(|(_, running)| *running >= SHOW_TIME_AFTER) {
        details.push(super::working::duration(running));
    }
    if now.is_some_and(|(_, running)| running >= BACKGROUND_AFTER) {
        details.push("esc stops, ctrl+b backgrounds".to_owned());
    }
    format!(
        "{} {doing} {}",
        painter.paint(Color::Moss, "exploring"),
        painter.paint(Color::Dim, &format!("· {}", details.join(" · ")))
    )
}

impl Interface {
    /// Writes the gathered block to the scrollback, if there is one.
    pub(super) fn flush_explored(&mut self) {
        if self.stream.exploring.steps.is_empty() {
            return;
        }
        let exploring = std::mem::take(&mut self.stream.exploring);
        self.separate_step();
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
            ["List .", "Search \"arial\""]
        );
        assert_eq!(
            shown("bash", "rg -n todo src").unwrap(),
            ["Search \"todo\" in src"]
        );
        assert_eq!(shown("bash", "git status").unwrap(), ["Run git status"]);
        assert_eq!(
            shown(
                "bash",
                "ls ~; cat notes.txt | head -n 5; echo ---; ls ~/Documents ~/Desktop 2>/dev/null"
            )
            .unwrap(),
            ["List ~, ~/Documents, ~/Desktop", "Read notes.txt"]
        );
        assert_eq!(
            shown("bash", "rg -n todo src 2>&1 | head -20").unwrap(),
            ["Search \"todo\" in src"]
        );
        assert_eq!(shown("glob", "*").unwrap(), ["Find * in ."]);
        assert_eq!(shown("glob", "*.rs in src").unwrap(), ["Find *.rs in src"]);
        assert_eq!(shown("skill", "my-text").unwrap(), ["Load skill my-text"]);
        assert_eq!(shown("read", "src/main.rs").unwrap(), ["Read src/main.rs"]);
    }

    #[test]
    fn quoted_patterns_and_hidden_errors_read_cleanly() {
        assert_eq!(
            shown(
                "bash",
                r#"ls -la ~/.config/ghostty/ 2>/dev/null; grep -n "link\|mouse\|click" ~/.config/x 2>/dev/null"#
            )
            .unwrap(),
            ["List ~/.config/ghostty/", "Search \"link|mouse|click\" in ~/.config/x"]
        );
        assert_eq!(
            shown(
                "bash",
                r#"grep -rn "Alt+O\|KeyCode::Char('o')" crates/ 2>/dev/null"#
            )
            .unwrap(),
            ["Search \"Alt+O|KeyCode::Char('o')\" in crates/"]
        );
        assert_eq!(
            shown(
                "bash",
                r#"grep -rn -i "cmd+click\|cmd-click" docs --include=*.md"#
            )
            .unwrap(),
            ["Search \"cmd+click|cmd-click\" in docs"]
        );
        assert_eq!(
            shown("bash", "find src -name '*.rs' -type f").unwrap(),
            ["Find *.rs in src"]
        );
        assert_eq!(
            shown("bash", "rg -g '*.toml' -e version .").unwrap(),
            ["Search \"version\" in ."]
        );
    }

    #[test]
    fn a_long_look_shows_its_time_and_how_to_stop_it() {
        let step = Step {
            verb: "Search",
            target: "\"needle\" in ~".to_owned(),
        };
        let exploring = Exploring::default();
        let plain = |seconds| {
            live_line(
                Painter::plain(),
                &exploring,
                Some((&step, std::time::Duration::from_secs(seconds))),
            )
        };
        assert!(!plain(1).contains("1s"));
        assert!(plain(10).contains("· 10s") && !plain(10).contains("ctrl+b"));
        assert!(plain(97).contains("esc stops, ctrl+b backgrounds"));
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
        let mut one = Exploring::default();
        one.steps.extend(steps("bash", "ls ~; cat a.txt").unwrap());
        one.calls = 1;
        let header = block_lines(Painter::plain(), &one, 200)[0].replace("\x1b[0m", "");
        assert_eq!(header, "│ explored ctrl+o");
        assert_eq!(lines[1], "│ ⎿ Run pwd");
        assert!(lines[2].starts_with("│   List ., ~/Downloads, /Applications"));
        assert_eq!(lines.len(), 5);
    }
}
