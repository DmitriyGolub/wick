//! Lines both the print mode and the interface show: tool calls, diffs, notices, the turn summary.

use std::time::Duration;

use wick_agent::TurnEnd;
use wick_wire::{Usage, WireError};

use crate::style::{Color, Painter};

pub const ANSWER_MARK: &str = "⢿";
pub const DONE_MARK: &str = "⠿";
pub const WAITING_MARK: &str = "⣿";
pub const FAILED_MARK: &str = "⡇";
pub const THOUGHT_MARK: &str = "∴";
const STEM: &str = "│ ";
/// The start of the line that stands for the lines left out of a long output.
pub const CUT_MARK: &str = "… +";
const DIFF_LINES_SHOWN: usize = 8;
const DIFF_WIDTH: usize = 72;

pub fn stem(painter: Painter, text: &str) -> String {
    format!("{}{text}", painter.paint(Color::Stem, STEM))
}

pub fn tool_line(painter: Painter, name: &str, summary: &str) -> String {
    let name = if name == "plan" { "todos" } else { name };
    let name = painter.paint(Color::Moss, &format!("{name:<5}"));
    stem(painter, &format!("{name} {summary}"))
}

/// The cache doctor's finding: dim, since it explains a slow request rather than asks for action.
pub fn cache_line(painter: Painter, text: &str) -> String {
    format!("  {}", painter.paint(Color::Dim, text))
}

/// The summary of a generation call with the model and the price it will run at.
pub fn with_media_note(
    tool: &str,
    arguments: &serde_json::Value,
    summary: &str,
    tools: &wick_tools::ToolContext,
) -> String {
    match wick_tools::approval_note(tool, arguments, tools) {
        Some(note) => format!("{summary}  ({note})"),
        None => summary.to_owned(),
    }
}

/// `⡇ failed · old not found ...`: one line of why, when it is known.
pub fn failed_line(painter: Painter, reason: Option<&str>) -> String {
    let reason: String = reason.map_or_else(String::new, |line| {
        format!(
            " · {}",
            line.trim().chars().take(ERROR_WIDTH).collect::<String>()
        )
    });
    stem(
        painter,
        &painter.paint(Color::Rose, &format!("{FAILED_MARK} failed{reason}")),
    )
}

pub fn notice_line(painter: Painter, text: &str) -> String {
    format!(
        "{} {}",
        painter.paint(Color::Amber, WAITING_MARK),
        painter.paint(Color::Amber, text)
    )
}

/// News from the agent in the interface, such as a retry or a fold: dim, as it needs no answer.
pub fn quiet_notice_line(painter: Painter, text: &str) -> String {
    painter.paint(Color::Dim, &format!("{WAITING_MARK} {text}"))
}

/// A question in amber with the keys that answer it, dim.
pub fn question_line(painter: Painter, question: &str, keys: &str) -> String {
    format!(
        "{}   {}",
        notice_line(painter, question),
        painter.paint(Color::Dim, keys)
    )
}

/// The changed lines of an `edit` result, on a red or green background.
pub fn diff_lines(painter: Painter, output: &str) -> Vec<String> {
    let changed: Vec<&str> = output
        .lines()
        .skip(1)
        .filter(|line| line.contains(" -") || line.contains(" +"))
        .collect();
    let mut lines: Vec<String> = changed
        .iter()
        .take(DIFF_LINES_SHOWN)
        .map(|line| {
            let added = line
                .trim_start()
                .split_once(' ')
                .is_some_and(|(_, rest)| rest.starts_with('+'));
            let color = if added { Color::Added } else { Color::Removed };
            let padded = format!("{line:<DIFF_WIDTH$}");
            stem(painter, &painter.on(color, &painter.paint(color, &padded)))
        })
        .collect();
    if changed.len() > DIFF_LINES_SHOWN {
        lines.push(stem(
            painter,
            &painter.paint(
                Color::Dim,
                &format!("… {} more lines", changed.len() - DIFF_LINES_SHOWN),
            ),
        ));
    }
    lines
}

/// Output lines shown under a finished command: the first ones, or the last ones after an error.
const PREVIEW_LINES: usize = 2;
const PREVIEW_WIDTH: usize = 100;
const ERROR_WIDTH: usize = 80;

/// A finished call: the call itself with how it ended, then a short look at what it gave.
pub fn tool_result_lines(
    painter: Painter,
    name: &str,
    summary: &str,
    output: &str,
    is_error: bool,
) -> Vec<String> {
    let call = tool_line(painter, name, summary);
    if name == wick_tools::browser::NAME {
        return crate::browser::result_lines(painter, call, output, is_error);
    }
    if name == "bash" {
        let (output, hint) = without_sandbox_hint(output);
        let (body, ending) = output.rsplit_once('\n').unwrap_or(("", output));
        let body = without_job_note(body);
        let ending = if hint {
            format!("{ending} · the sandbox may have blocked it")
        } else {
            ending.to_owned()
        };
        let color = if is_error { Color::Rose } else { Color::Moss };
        let mut lines = vec![format!(
            "{call} {}",
            painter.paint(color, &format!("· {ending}"))
        )];
        lines.extend(preview(painter, body, is_error));
        return lines;
    }
    if wick_tools::is_media_tool(name) && !is_error {
        let details = output
            .split_once(" (")
            .and_then(|(_, rest)| rest.split_once(')'))
            .map_or(output, |(inside, _)| inside);
        return vec![format!(
            "{call} {}",
            painter.paint(Color::Dim, &format!("· {details}"))
        )];
    }
    if is_error {
        let reason: String = output
            .lines()
            .next()
            .unwrap_or("failed")
            .chars()
            .take(ERROR_WIDTH)
            .collect();
        return vec![format!(
            "{call} {}",
            painter.paint(Color::Rose, &format!("· {reason}"))
        )];
    }
    let mut lines = vec![call];
    if name == "agent" {
        lines.extend(preview(painter, output, false));
    }
    if name == "edit" {
        lines.extend(diff_lines(painter, output));
    }
    lines
}

/// A command's output without the advice for the model that `bash` adds after a blocked run.
pub fn without_sandbox_hint(output: &str) -> (&str, bool) {
    match output.rsplit_once('\n') {
        Some((rest, last)) if last.starts_with("sandbox: this may have been blocked") => {
            (rest, true)
        }
        _ => (output, false),
    }
}

/// The output of a command that went on as a job, without the note that tells the model how
/// to reach it.
fn without_job_note(body: &str) -> &str {
    match body.rsplit_once('\n') {
        Some((rest, last)) if is_job_note(last) => rest,
        None if is_job_note(body) => "",
        _ => body,
    }
}

fn is_job_note(line: &str) -> bool {
    line.contains("bash_output {\"id\": \"job") && line.ends_with("bash_kill stops it")
}

/// A short look at a command's output under a branch: its first lines, or its last ones when
/// it failed, since the error is at the end; the rest counted. Nothing for no output.
fn preview(painter: Painter, body: &str, failed: bool) -> Vec<String> {
    let lines: Vec<&str> = body.trim_end().lines().collect();
    let shown: Vec<String> = if lines.len() <= PREVIEW_LINES + 1 {
        lines.iter().map(|line| (*line).to_owned()).collect()
    } else {
        let hidden = format!("{CUT_MARK}{} lines", lines.len() - PREVIEW_LINES);
        let kept = if failed {
            let start = first_failure(&lines).min(lines.len() - PREVIEW_LINES);
            &lines[start..start + PREVIEW_LINES]
        } else {
            &lines[..PREVIEW_LINES]
        };
        let kept = kept.iter().map(|line| (*line).to_owned());
        if failed {
            std::iter::once(hidden).chain(kept).collect()
        } else {
            kept.chain(std::iter::once(hidden)).collect()
        }
    };
    shown
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let branch = if index == 0 { "⎿ " } else { "  " };
            let line: String = line.chars().take(PREVIEW_WIDTH).collect();
            stem(
                painter,
                &format!(
                    "{}{}",
                    painter.paint(Color::Stem, branch),
                    painter.paint(Color::Dim, &line)
                ),
            )
        })
        .collect()
}

/// The line that says why a call failed: for a command, its first line that reads as an
/// error and its ending, such as `exit 1`; for other tools, their first line.
pub fn failure_reason(name: &str, output: &str) -> Option<String> {
    let lines: Vec<&str> = output
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if name != "bash" {
        return lines.first().map(|line| (*line).to_owned());
    }
    let (ending, body) = lines.split_last()?;
    let found = body
        .iter()
        .position(|line| reads_as_error(line))
        .map(|index| body[index]);
    Some(found.map_or_else(
        || (*ending).to_owned(),
        |line| format!("{} ({})", line.trim(), ending.trim()),
    ))
}

fn reads_as_error(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("error")
        || lower.contains("panicked")
        || line.contains("FAIL")
        || line.contains('✗')
        || line.contains('×')
}

/// Where a failed command says what went wrong: its first line that reads as an error, or its
/// last lines. Test runners and compilers end with timings and counts, not with the failure.
fn first_failure(lines: &[&str]) -> usize {
    lines
        .iter()
        .position(|line| reads_as_error(line))
        .unwrap_or(lines.len().saturating_sub(PREVIEW_LINES))
}

pub fn thought_line(painter: Painter, seconds: u64) -> String {
    painter.italic(Color::Dim, &format!("{THOUGHT_MARK} thought {seconds}s"))
}

/// `cache 75%`: the share of prompt tokens the server read from its cache. Nothing until it
/// reports a cached token: LM Studio and some other local servers never do, and `cache 0%`
/// would be false.
pub fn cache_share(usage: Usage) -> Option<String> {
    (usage.cache_read > 0).then(|| format!("cache {:.0}%", usage.cache_hit_rate() * 100.0))
}

pub fn finish_line(painter: Painter, usage: Usage, elapsed_ms: u64) -> String {
    let seconds = Duration::from_millis(elapsed_ms).as_secs();
    let cache = cache_share(usage).map_or_else(String::new, |share| format!(" · {share}"));
    let text = format!("{}{cache} · {seconds}s", in_out(usage));
    format!(
        "{} {}",
        painter.paint(Color::Moss, DONE_MARK),
        painter.paint(Color::Dim, &text)
    )
}

/// Why a turn ended without an answer, when it was not stopped; `hint` rewrites the
/// provider's advice for where it is shown.
pub fn turn_failure(end: &TurnEnd, hint: impl Fn(&str) -> String) -> Option<String> {
    match end {
        TurnEnd::Answered { .. } | TurnEnd::Cancelled => None,
        TurnEnd::StepLimit => Some("stopped after too many steps".to_owned()),
        TurnEnd::Looping { reason } => Some(format!(
            "stopped: the model went round in circles ({reason}); say what to try instead"
        )),
        TurnEnd::Blocked { reason } => Some(format!("blocked by a hook: {reason}")),
        TurnEnd::Failed(WireError::Permanent {
            message,
            hint: advice,
        }) => Some(format!("{message} · {}", hint(advice))),
        TurnEnd::Failed(WireError::Transient { message, .. }) => {
            Some(format!("{message} · gave up after retries"))
        }
    }
}

/// What a call does, as the words before its target: `running`, `searching the web for`.
pub fn tool_verb(name: &str) -> Option<&'static str> {
    let verb = match name {
        "read" => "reading",
        "bash" => "running",
        "grep" => "searching for",
        "glob" => "finding",
        "edit" => "editing",
        "write" => "writing",
        "web_fetch" => "fetching",
        "web_search" => "searching the web for",
        "browser" => "in the browser:",
        "agent" => "a subagent works on",
        _ => return None,
    };
    Some(verb)
}

/// `57.1k in · 1.2k out`: what went in, the cache included, and what came out.
pub fn in_out(usage: Usage) -> String {
    format!(
        "{} in · {} out",
        thousands(usage.input + usage.cache_read),
        thousands(usage.output)
    )
}

pub fn thousands(count: u64) -> String {
    match count {
        0..1000 => count.to_string(),
        1000..1_000_000 => format!("{:.1}k", count as f64 / 1000.0),
        _ => format!("{:.1}M", count as f64 / 1_000_000.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_named_in_one_line() {
        let test = "> test\n FAIL tests/a.test.ts > adds\n Duration 151ms\nexit 1";
        assert_eq!(
            failure_reason("bash", test).as_deref(),
            Some("FAIL tests/a.test.ts > adds (exit 1)")
        );
        assert_eq!(failure_reason("bash", "exit 2").as_deref(), Some("exit 2"));
        assert_eq!(
            failure_reason("edit", "a.ts: old not found\nclosest lines").as_deref(),
            Some("a.ts: old not found")
        );
        assert_eq!(
            failed_line(Painter::plain(), Some("a.ts: old not found")),
            format!("│ {FAILED_MARK} failed · a.ts: old not found")
        );
    }

    #[test]
    fn a_failed_command_shows_its_first_error_rather_than_its_timings() {
        let output = "> test\n\n RUN v3\n FAIL tests/a.test.ts > adds\nAssertionError: expected 3 to be 2\n\n Tests 1 failed\n Start at 14:28\n Duration 151ms\nexit 1";
        let lines = tool_result_lines(Painter::plain(), "bash", "npm test", output, true);
        assert_eq!(lines[2], "│    FAIL tests/a.test.ts > adds", "{lines:?}");
        assert_eq!(
            lines[3], "│   AssertionError: expected 3 to be 2",
            "{lines:?}"
        );
        let quiet = "one\ntwo\nthree\nfour\nexit 1";
        let lines = tool_result_lines(Painter::plain(), "bash", "run", quiet, true);
        assert_eq!(lines[2..], ["│   three", "│   four"], "{lines:?}");
    }

    #[test]
    fn the_cache_share_shows_only_once_the_server_reports_one() {
        let silent = Usage {
            input: 5000,
            output: 100,
            ..Usage::default()
        };
        assert_eq!(cache_share(silent), None);
        assert_eq!(
            finish_line(Painter::plain(), silent, 3000),
            format!("{DONE_MARK} 5.0k in · 100 out · 3s")
        );
        let reported = Usage {
            input: 1000,
            cache_read: 3000,
            ..Usage::default()
        };
        assert_eq!(cache_share(reported).as_deref(), Some("cache 75%"));
    }

    #[test]
    fn a_command_gone_on_as_a_job_shows_its_output_without_the_note_for_the_model() {
        let note = "bash_output {\"id\": \"job1\"} with wait or until reads on, bash_kill stops it";
        let output = format!("start\n{note}\nstill running after 3s as job1");
        let lines = tool_result_lines(Painter::plain(), "bash", "sleep 9", &output, false);
        assert_eq!(
            lines,
            [
                "│ bash  sleep 9 · still running after 3s as job1",
                "│ ⎿ start"
            ]
        );
        let moved = format!(
            "the user moved this command to the background; it still runs. {note}\nmoved to background as job1"
        );
        let lines = tool_result_lines(Painter::plain(), "bash", "sleep 9", &moved, false);
        assert_eq!(lines, ["│ bash  sleep 9 · moved to background as job1"]);
    }

    #[test]
    fn command_shows_its_ending_and_a_short_preview() {
        let output = (1..=8)
            .map(|number| number.to_string())
            .collect::<Vec<_>>()
            .join("\n")
            + "\nexit 0";
        let lines = tool_result_lines(Painter::plain(), "bash", "seq 8", &output, false);
        assert_eq!(
            lines,
            ["│ bash  seq 8 · exit 0", "│ ⎿ 1", "│   2", "│   … +6 lines"]
        );
        let failed = tool_result_lines(Painter::plain(), "bash", "seq 8", &output, true);
        assert_eq!(failed[1], "│ ⎿ … +6 lines");
        assert_eq!(failed[3], "│   8");
        let quiet = tool_result_lines(Painter::plain(), "bash", "true", "exit 0", false);
        assert_eq!(quiet, ["│ bash  true · exit 0"]);
    }

    #[test]
    fn a_blocked_command_ends_with_its_exit_not_the_advice() {
        let output = "touch: /etc/x: Operation not permitted\nexit 1\nsandbox: this may have been \
                      blocked by the sandbox (no writes).";
        let lines = tool_result_lines(Painter::plain(), "bash", "touch /etc/x", output, true);
        assert_eq!(
            lines[0],
            "│ bash  touch /etc/x · exit 1 · the sandbox may have blocked it"
        );
        assert_eq!(lines.len(), 2);
    }

    #[test]
    fn image_line_shows_size_and_backend() {
        let output = "created art/fox.png (1024x768, 312 KB, drawthings)";
        let lines = tool_result_lines(
            Painter::plain(),
            "image_generate",
            "art/fox.png",
            output,
            false,
        );
        assert_eq!(
            lines,
            ["│ image_generate art/fox.png · 1024x768, 312 KB, drawthings"]
        );
    }

    #[test]
    fn video_line_shows_length_and_backend() {
        let output = "created clips/fox.mp4 (8.0 s, 1280x720, 3.1 MB, openrouter/google/veo-3.1)";
        let lines = tool_result_lines(
            Painter::plain(),
            "video_generate",
            "clips/fox.mp4",
            output,
            false,
        );
        assert_eq!(
            lines,
            ["│ video_generate clips/fox.mp4 · 8.0 s, 1280x720, 3.1 MB, openrouter/google/veo-3.1"]
        );
    }

    #[test]
    fn a_failed_turn_says_why_and_a_stopped_one_is_left_to_the_caller() {
        let failed = TurnEnd::Failed(WireError::Permanent {
            message: "no credit".into(),
            hint: "/model picks another provider".into(),
        });
        assert_eq!(
            turn_failure(&failed, |hint| hint.replace("/model", "-m")).as_deref(),
            Some("no credit · -m picks another provider")
        );
        assert_eq!(turn_failure(&TurnEnd::Cancelled, str::to_owned), None);
        assert_eq!(
            turn_failure(&TurnEnd::StepLimit, str::to_owned).as_deref(),
            Some("stopped after too many steps")
        );
    }

    #[test]
    fn counts_read_short() {
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(9_697), "9.7k");
    }
}
