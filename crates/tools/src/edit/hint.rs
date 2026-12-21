//! What to tell the model when its `old` text is not in the file: the lines that come closest,
//! with their numbers, so it can copy them instead of reading the file again.

use std::collections::HashMap;
use std::fmt::Write;

/// Below this share of matching character pairs a window is not worth showing.
const LEAST_SIMILAR: f64 = 0.5;
/// Lines of `old` compared per window; enough to find the place, cheap on big files.
const COMPARED_LINES: usize = 12;
/// Lines shown at most, so a long `old` does not echo a whole function back.
const SHOWN_LINES: usize = 16;

/// How often each pair of neighbouring characters occurs in a line.
type Pairs = HashMap<(char, char), usize>;

pub fn closest(text: &str, old: &str) -> String {
    let wanted: Vec<&str> = old.lines().collect();
    let lines: Vec<&str> = text.lines().collect();
    match best_window(&lines, &wanted) {
        Some(first) => {
            let count = wanted.len().min(lines.len() - first);
            let mut hint = format!(
                "old not found; the closest text is at lines {}-{}, copy old from it exactly:\n",
                first + 1,
                first + count
            );
            for (offset, line) in lines[first..first + count]
                .iter()
                .take(SHOWN_LINES)
                .enumerate()
            {
                let _ = writeln!(hint, "{:>6}│{line}", first + offset + 1);
            }
            hint.trim_end().to_owned()
        }
        None => "old not found and nothing in the file is close; read the file again".into(),
    }
}

fn best_window(lines: &[&str], wanted: &[&str]) -> Option<usize> {
    let compared: Vec<(usize, Pairs)> = wanted
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .take(COMPARED_LINES)
        .map(|(offset, line)| (offset, pairs(line.trim())))
        .collect();
    if compared.is_empty() {
        return None;
    }
    let mut cache: HashMap<usize, Pairs> = HashMap::new();
    let mut best: Option<(f64, usize)> = None;
    let last_start = lines.len().saturating_sub(1);
    for first in 0..=last_start {
        let mut total = 0.0;
        for (offset, wanted_pairs) in &compared {
            let Some(line) = lines.get(first + offset) else {
                continue;
            };
            let file_pairs = cache
                .entry(first + offset)
                .or_insert_with(|| pairs(line.trim()));
            total += similarity(wanted_pairs, file_pairs);
        }
        let score = total / compared.len() as f64;
        if best.is_none_or(|(top, _)| score > top) {
            best = Some((score, first));
        }
        cache.remove(&first);
    }
    best.filter(|(score, _)| *score >= LEAST_SIMILAR)
        .map(|(_, first)| first)
}

/// Counts of neighbouring character pairs, the base of the Dice similarity.
fn pairs(line: &str) -> Pairs {
    let characters: Vec<char> = line.chars().collect();
    let mut counts = HashMap::new();
    for pair in characters.windows(2) {
        *counts.entry((pair[0], pair[1])).or_insert(0) += 1;
    }
    counts
}

fn similarity(left: &Pairs, right: &Pairs) -> f64 {
    let total: usize = left.values().sum::<usize>() + right.values().sum::<usize>();
    if total == 0 {
        return if left.is_empty() && right.is_empty() {
            1.0
        } else {
            0.0
        };
    }
    let shared: usize = left
        .iter()
        .map(|(pair, count)| right.get(pair).map_or(0, |other| (*other).min(*count)))
        .sum();
    (2 * shared) as f64 / total as f64
}
