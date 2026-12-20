//! Picks the passages of a page that answer a query: BM25 over paragraph-sized passages, with the
//! nearest heading counted as part of each passage.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// Passages grow to about this many characters before a new one starts.
const PASSAGE_TARGET: usize = 700;
const K1: f64 = 1.2;
const B: f64 = 0.75;
const STOP_WORDS: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "do", "does", "for", "from", "how",
    "i", "in", "is", "it", "of", "on", "or", "that", "the", "this", "to", "what", "when", "where",
    "which", "who", "why", "with", "you", "your",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passage {
    pub heading: String,
    pub text: String,
    /// Which page the passage came from, for passages pooled from several pages.
    pub page: usize,
    pub position: usize,
}

/// Splits markdown into passages at blank lines, merging short paragraphs under one heading and
/// keeping code blocks whole.
pub fn passages(markdown: &str, page: usize) -> Vec<Passage> {
    let mut found = Vec::new();
    let mut heading = String::new();
    let mut current = String::new();
    let mut in_code = false;
    let mut flush = |heading: &str, current: &mut String| {
        if !current.trim().is_empty() {
            found.push(Passage {
                heading: heading.to_owned(),
                text: current.trim().to_owned(),
                page,
                position: found.len(),
            });
        }
        current.clear();
    };
    for line in markdown.lines() {
        if line.starts_with("```") {
            in_code = !in_code;
        }
        if !in_code && line.starts_with('#') {
            flush(&heading, &mut current);
            line.trim_start_matches('#').trim().clone_into(&mut heading);
            continue;
        }
        let boundary = !in_code && line.trim().is_empty();
        if boundary && current.len() >= PASSAGE_TARGET {
            flush(&heading, &mut current);
            continue;
        }
        if current.len() >= PASSAGE_TARGET * 3 && !in_code {
            flush(&heading, &mut current);
        }
        current.push_str(line);
        current.push('\n');
    }
    flush(&heading, &mut current);
    found
}

/// Lowercase words with stop words dropped and a plain `s` plural folded.
pub fn terms(text: &str) -> Vec<String> {
    text.split(|character: char| !character.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .filter(|word| !STOP_WORDS.contains(&word.as_str()))
        .map(|word| {
            if word.len() > 3 && word.ends_with('s') && !word.ends_with("ss") {
                word[..word.len() - 1].to_owned()
            } else {
                word
            }
        })
        .collect()
}

/// BM25 score of every passage for the query, in passage order.
pub fn scores(passages: &[Passage], query: &str) -> Vec<f64> {
    let wanted: HashSet<String> = terms(query).into_iter().collect();
    if wanted.is_empty() || passages.is_empty() {
        return vec![0.0; passages.len()];
    }
    let counted: Vec<(HashMap<String, usize>, usize)> = passages
        .iter()
        .map(|passage| {
            let words = terms(&format!("{} {}", passage.heading, passage.text));
            let length = words.len();
            let mut counts = HashMap::new();
            for word in words.into_iter().filter(|word| wanted.contains(word)) {
                *counts.entry(word).or_insert(0) += 1;
            }
            (counts, length)
        })
        .collect();
    let total = counted.len() as f64;
    let average = counted
        .iter()
        .map(|(_, length)| *length as f64)
        .sum::<f64>()
        / total;
    let idf: HashMap<&String, f64> = wanted
        .iter()
        .map(|term| {
            let containing = counted
                .iter()
                .filter(|(counts, _)| counts.contains_key(term))
                .count() as f64;
            (
                term,
                ((total - containing + 0.5) / (containing + 0.5) + 1.0).ln(),
            )
        })
        .collect();
    let phrase = query.trim().to_lowercase();
    counted
        .iter()
        .zip(passages)
        .map(|((counts, length), passage)| {
            let normalizer = K1 * (1.0 - B + B * (*length as f64) / average.max(1.0));
            let bm25: f64 = counts
                .iter()
                .map(|(term, count)| {
                    let count = *count as f64;
                    idf.get(term).copied().unwrap_or(0.0) * count * (K1 + 1.0)
                        / (count + normalizer)
                })
                .sum();
            let exact = phrase.contains(' ') && passage.text.to_lowercase().contains(&phrase);
            bm25 + if exact { 1.0 } else { 0.0 }
        })
        .collect()
}

/// The best passages that fit in `budget` characters, back in reading order.
pub fn best(passages: &[Passage], query: &str, budget: usize) -> Vec<Passage> {
    let scores = scores(passages, query);
    let mut order: Vec<usize> = (0..passages.len())
        .filter(|index| scores[*index] > 0.0)
        .collect();
    order.sort_by(|first, second| scores[*second].total_cmp(&scores[*first]));
    let mut chosen = Vec::new();
    let mut used = 0;
    for index in order {
        let size = passages[index].text.len() + passages[index].heading.len();
        if used + size > budget && !chosen.is_empty() {
            continue;
        }
        used += size;
        chosen.push(passages[index].clone());
        if used >= budget {
            break;
        }
    }
    chosen.sort_by_key(|passage| (passage.page, passage.position));
    chosen
}

/// Passages as markdown, each under its heading, with `…` where text was left out.
pub fn render(chosen: &[Passage], budget: usize) -> String {
    let mut text = String::new();
    let mut last: Option<(&str, usize)> = None;
    for passage in chosen {
        let follows = last.is_some_and(|(_, position)| position + 1 == passage.position);
        if !text.is_empty() {
            text.push_str(if follows { "\n\n" } else { "\n\n…\n\n" });
        }
        let same_heading = last.is_some_and(|(heading, _)| heading == passage.heading);
        if !passage.heading.is_empty() && !same_heading {
            let _ = write!(text, "## {}\n\n", passage.heading);
        }
        let room = budget.saturating_sub(text.len()).max(200);
        text.push_str(&cut_at_char(&passage.text, room));
        last = Some((&passage.heading, passage.position));
    }
    text
}

fn cut_at_char(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "# Install\n\nRun the installer from the release page.\n\n# Configure\n\n\
        Set the cache size in config.toml with cache_size.\n\n# Troubleshooting\n\n\
        If the cache grows too large, lower cache_size or clear the cache folder.\n\n\
        # License\n\nApache 2.0.";

    #[test]
    fn splits_under_headings() {
        let found = passages(PAGE, 0);
        assert_eq!(found.len(), 4);
        assert_eq!(found[1].heading, "Configure");
        assert!(found[1].text.starts_with("Set the cache size"));
    }

    #[test]
    fn ranks_passages_that_answer_the_query_first() {
        let found = passages(PAGE, 0);
        let scores = scores(&found, "how to change the cache size");
        assert!(scores[1] > scores[0] && scores[2] > scores[0] && scores[3] == 0.0);
        let chosen = best(&found, "cache size", 10_000);
        assert_eq!(chosen.len(), 2);
        let text = render(&chosen, 10_000);
        assert!(
            text.starts_with("## Configure\n\nSet the cache size"),
            "{text}"
        );
        assert!(text.contains("## Troubleshooting"));
        assert!(!text.contains("License"));
    }

    #[test]
    fn folds_plurals_and_drops_stop_words() {
        assert_eq!(terms("How do the Caches work?"), ["cache", "work"]);
    }

    #[test]
    fn keeps_to_the_budget() {
        let long = format!(
            "# A\n\n{}\n\n# B\n\n{}",
            "cache ".repeat(200),
            "cache ".repeat(200)
        );
        let found = passages(&long, 0);
        assert_eq!(best(&found, "cache", 1300).len(), 1);
    }
}
