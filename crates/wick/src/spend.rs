//! The spend ledger: one line per model reply or made medium in `<state>/spend.jsonl`, so
//! `/usage` can say what today, the last week and the last month cost across sessions.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use wick_wire::Usage;

const DAY_SECONDS: u64 = 86_400;
/// Lines older than this leave the ledger when wick starts.
pub const KEEP_DAYS: u64 = 90;

/// Who spent: the conversation, a subagent, a workflow step, a side question or a media tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Main,
    Subagent,
    Workflow,
    Side,
    Media,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Main => "main",
            Self::Subagent => "subagent",
            Self::Workflow => "workflow",
            Self::Side => "side question",
            Self::Media => "media",
        }
    }
}

/// One ledger line.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    pub at: u64,
    pub session: String,
    pub model: String,
    pub kind: Kind,
    /// `image`, `video` or `speech` for a made medium.
    pub media: Option<String>,
    pub usage: Usage,
    /// `None` when the price is unknown; a local model is free.
    pub dollars: Option<f64>,
    pub local: bool,
}

/// What a span of the ledger cost: dollars where known, and how many lines had no price or
/// ran on a local model.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Totals {
    pub dollars: f64,
    pub unknown: usize,
    pub local: usize,
    pub lines: usize,
}

impl Totals {
    pub fn add(&mut self, dollars: Option<f64>, local: bool) {
        self.lines += 1;
        match (local, dollars) {
            (true, _) => self.local += 1,
            (false, Some(dollars)) => self.dollars += dollars,
            (false, None) => self.unknown += 1,
        }
    }

    /// `$0.42 · 3 unknown · 5 local · free`, or `nothing` for an empty span.
    pub fn label(&self) -> String {
        if self.lines == 0 {
            return "nothing".into();
        }
        let priced = self.lines - self.unknown - self.local;
        let mut parts = Vec::new();
        if priced > 0 {
            parts.push(dollars_label(self.dollars));
        }
        if self.unknown > 0 {
            parts.push(format!("{} without a price", self.unknown));
        }
        if self.local > 0 {
            parts.push(format!("{} local · free", self.local));
        }
        parts.join(" · ")
    }
}

/// `$0.12`; below a cent, two digits that are not zero: `$0.0040`, `$0.000029`.
pub fn dollars_label(dollars: f64) -> String {
    if dollars <= 0.0 || dollars >= 0.01 {
        return format!("${dollars:.2}");
    }
    let mut decimals = 2;
    let mut threshold = 0.01;
    while dollars < threshold && decimals < 8 {
        decimals += 1;
        threshold /= 10.0;
    }
    let decimals = decimals + 1;
    format!("${dollars:.decimals$}")
}

pub fn ledger_file(state: &Path) -> PathBuf {
    state.join("spend.jsonl")
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// The start of the local day `at` falls in.
pub fn day_start(at: u64) -> u64 {
    day_start_at_offset(at, crate::clock::utc_offset())
}

/// The start of the day `at` falls in, for a clock `offset` seconds ahead of UTC.
fn day_start_at_offset(at: u64, offset: i64) -> u64 {
    let day = DAY_SECONDS.cast_signed();
    let local = at.cast_signed() + offset;
    (local - local.rem_euclid(day) - offset)
        .max(0)
        .cast_unsigned()
}

pub fn append(file: &Path, record: &Record) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut line = json!({
        "at": record.at,
        "session": record.session,
        "model": record.model,
        "kind": record.kind.name(),
        "input": record.usage.input,
        "cached": record.usage.cache_read,
        "written": record.usage.cache_write,
        "output": record.usage.output,
        "dollars": record.dollars,
    });
    if let Some(media) = &record.media {
        line["media"] = json!(media);
    }
    if record.local {
        line["local"] = json!(true);
    }
    let mut opened = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?;
    writeln!(opened, "{line}")
}

/// Drops lines older than `KEEP_DAYS`; the file is written only when some went.
pub fn prune(file: &Path, now: u64) -> std::io::Result<()> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Ok(());
    };
    let oldest = now.saturating_sub(KEEP_DAYS * DAY_SECONDS);
    let kept: Vec<&str> = text
        .lines()
        .filter(|line| line_time(line).is_some_and(|at| at >= oldest))
        .collect();
    if kept.len() == text.lines().count() {
        return Ok(());
    }
    let mut body = kept.join("\n");
    if !body.is_empty() {
        body.push('\n');
    }
    std::fs::write(file, body)
}

fn line_time(line: &str) -> Option<u64> {
    serde_json::from_str::<Value>(line).ok()?["at"].as_u64()
}

/// The totals of every line at or after each of `starts`, in one pass over the file.
pub fn totals_since(file: &Path, starts: &[u64]) -> Vec<Totals> {
    let mut totals = vec![Totals::default(); starts.len()];
    let Ok(text) = std::fs::read_to_string(file) else {
        return totals;
    };
    for entry in text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        let at = entry["at"].as_u64().unwrap_or(0);
        let local = entry["local"].as_bool() == Some(true);
        for (total, start) in totals.iter_mut().zip(starts) {
            if at >= *start {
                total.add(entry["dollars"].as_f64(), local);
            }
        }
    }
    totals
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(at: u64, dollars: Option<f64>, local: bool) -> Record {
        Record {
            at,
            session: "s1".into(),
            model: "fake".into(),
            kind: Kind::Main,
            media: None,
            usage: Usage {
                input: 1452,
                output: 11,
                ..Usage::default()
            },
            dollars,
            local,
        }
    }

    #[test]
    fn today_starts_at_local_midnight() {
        let noon_utc = 20 * DAY_SECONDS + 12 * 3600;
        assert_eq!(day_start_at_offset(noon_utc, 0), 20 * DAY_SECONDS);
        assert_eq!(
            day_start_at_offset(noon_utc, 3 * 3600),
            20 * DAY_SECONDS - 3 * 3600
        );
        let late_evening_in_new_york = 21 * DAY_SECONDS + 2 * 3600;
        assert_eq!(
            day_start_at_offset(late_evening_in_new_york, -5 * 3600),
            20 * DAY_SECONDS + 5 * 3600
        );
        assert_eq!(day_start_at_offset(100, 3600), 0);
    }

    #[test]
    fn totals_count_unknown_and_local_apart_and_old_lines_are_pruned() {
        let folder = tempfile::tempdir().unwrap();
        let file = ledger_file(folder.path());
        let now = 200 * DAY_SECONDS + 3_600;
        append(&file, &record(now - 100 * DAY_SECONDS, Some(5.0), false)).unwrap();
        append(&file, &record(now - 10 * DAY_SECONDS, Some(0.5), false)).unwrap();
        append(&file, &record(now - 60, Some(0.000_029_26), false)).unwrap();
        append(&file, &record(now - 30, None, false)).unwrap();
        append(&file, &record(now - 20, Some(0.0), true)).unwrap();
        let starts = [
            day_start(now),
            now - 7 * DAY_SECONDS,
            now - 30 * DAY_SECONDS,
        ];
        let [today, week, month] = totals_since(&file, &starts)[..] else {
            panic!("three spans");
        };
        assert_eq!((today.lines, today.unknown, today.local), (3, 1, 1));
        assert_eq!(
            today.label(),
            "$0.000029 · 1 without a price · 1 local · free"
        );
        assert_eq!(dollars_label(0.004), "$0.0040");
        assert_eq!(dollars_label(1.5), "$1.50");
        assert_eq!(week.lines, 3);
        assert!((month.dollars - 0.500_029_26).abs() < 1e-9);
        prune(&file, now).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 4);
        assert_eq!(Totals::default().label(), "nothing");
        let mut local = Totals::default();
        local.add(Some(0.0), true);
        assert_eq!(local.label(), "1 local · free");
    }
}
