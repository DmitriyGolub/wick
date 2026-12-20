//! Line diffs for approvals and the transcript: the changed lines with a few around them.

use crate::style::{Color, Painter};

/// Unchanged lines shown around a change.
pub const CONTEXT: usize = 3;
/// Above this many cells the middle of two texts is shown as removed, then added.
const MOST_CELLS: usize = 1_000_000;
const LINE_WIDTH: usize = 72;
const TAB: &str = "    ";
const STEM: &str = "│ ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Context,
    Removed,
    Added,
}

/// One line of a diff, numbered in the old text, or in the new one when it was added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Line {
        kind: Kind,
        number: usize,
        text: String,
    },
    Gap,
}

/// What changes from `old` to `new`, with `context` unchanged lines around each change.
pub fn between(old: &str, new: &str, context: usize) -> Vec<Row> {
    let before: Vec<&str> = old.lines().collect();
    let after: Vec<&str> = new.lines().collect();
    let steps = steps(&before, &after);
    let near: Vec<bool> = (0..steps.len())
        .map(|index| {
            let start = index.saturating_sub(context);
            let end = (index + context + 1).min(steps.len());
            steps[start..end]
                .iter()
                .any(|step| step.kind != Kind::Context)
        })
        .collect();
    let mut rows = Vec::new();
    let mut skipped = false;
    for (step, shown) in steps.iter().zip(near) {
        if !shown {
            skipped = true;
            continue;
        }
        if skipped && !rows.is_empty() {
            rows.push(Row::Gap);
        }
        skipped = false;
        let (number, text) = match step.kind {
            Kind::Added => (step.new + 1, after[step.new]),
            _ => (step.old + 1, before[step.old]),
        };
        rows.push(Row::Line {
            kind: step.kind,
            number,
            text: text.to_owned(),
        });
    }
    rows
}

/// The lines of a new file, all of them added.
pub fn created(text: &str) -> Vec<Row> {
    text.lines()
        .enumerate()
        .map(|(index, line)| Row::Line {
            kind: Kind::Added,
            number: index + 1,
            text: line.to_owned(),
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
struct Step {
    kind: Kind,
    old: usize,
    new: usize,
}

/// Every line of both texts in order: kept, removed or added.
fn steps(before: &[&str], after: &[&str]) -> Vec<Step> {
    let same_start = before
        .iter()
        .zip(after)
        .take_while(|(left, right)| left == right)
        .count();
    let same_end = before[same_start..]
        .iter()
        .rev()
        .zip(after[same_start..].iter().rev())
        .take_while(|(left, right)| left == right)
        .count();
    let old_end = before.len() - same_end;
    let new_end = after.len() - same_end;
    let kept = |old: usize, new: usize| Step {
        kind: Kind::Context,
        old,
        new,
    };
    let mut steps: Vec<Step> = (0..same_start).map(|index| kept(index, index)).collect();
    steps.extend(middle(
        &before[same_start..old_end],
        &after[same_start..new_end],
        same_start,
    ));
    steps.extend((0..same_end).map(|offset| kept(old_end + offset, new_end + offset)));
    steps
}

/// The changed middle by the longest common subsequence, or removed then added when too big.
fn middle(before: &[&str], after: &[&str], offset: usize) -> Vec<Step> {
    let step = |kind, old: usize, new: usize| Step {
        kind,
        old: old + offset,
        new: new + offset,
    };
    if before.len().saturating_mul(after.len()) > MOST_CELLS {
        let removed = (0..before.len()).map(|index| step(Kind::Removed, index, 0));
        let added = (0..after.len()).map(|index| step(Kind::Added, 0, index));
        return removed.chain(added).collect();
    }
    let columns = after.len() + 1;
    let mut longest = vec![0_u32; (before.len() + 1) * columns];
    for old in (0..before.len()).rev() {
        for new in (0..after.len()).rev() {
            longest[old * columns + new] = if before[old] == after[new] {
                longest[(old + 1) * columns + new + 1] + 1
            } else {
                longest[(old + 1) * columns + new].max(longest[old * columns + new + 1])
            };
        }
    }
    let (mut old, mut new) = (0, 0);
    let mut steps = Vec::new();
    while old < before.len() || new < after.len() {
        if old < before.len() && new < after.len() && before[old] == after[new] {
            steps.push(step(Kind::Context, old, new));
            old += 1;
            new += 1;
        } else if new < after.len()
            && (old == before.len()
                || longest[old * columns + new + 1] > longest[(old + 1) * columns + new])
        {
            steps.push(step(Kind::Added, old, new));
            new += 1;
        } else {
            steps.push(step(Kind::Removed, old, new));
            old += 1;
        }
    }
    steps
}

/// The rows as colored lines under a stem, at most `most` of them and a count of the rest.
pub fn render(painter: Painter, rows: &[Row], most: usize) -> Vec<String> {
    let stem = |text: String| format!("{}{text}", painter.paint(Color::Stem, STEM));
    let mut lines: Vec<String> = rows
        .iter()
        .take(most)
        .map(|row| stem(render_row(painter, row)))
        .collect();
    let hidden = rows.len().saturating_sub(most);
    if hidden > 0 {
        let text = format!("… {hidden} more lines");
        lines.push(stem(painter.paint(Color::Dim, &text)));
    }
    lines
}

fn render_row(painter: Painter, row: &Row) -> String {
    let Row::Line { kind, number, text } = row else {
        return painter.paint(Color::Dim, "   ⋮");
    };
    let text = text.replace('\t', TAB).replace('\r', "");
    let (sign, color) = match kind {
        Kind::Context => (' ', None),
        Kind::Removed => ('-', Some(Color::Removed)),
        Kind::Added => ('+', Some(Color::Added)),
    };
    let line = format!("{number:>4} {sign}{text}");
    match color {
        None => painter.paint(Color::Dim, &line),
        Some(color) => {
            let padded = format!("{line:<LINE_WIDTH$}");
            painter.on(color, &painter.paint(color, &padded))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Gap => "⋮".to_owned(),
                Row::Line { kind, number, text } => {
                    let sign = match kind {
                        Kind::Context => ' ',
                        Kind::Removed => '-',
                        Kind::Added => '+',
                    };
                    format!("{number}{sign}{text}")
                }
            })
            .collect()
    }

    #[test]
    fn shows_changes_with_context_and_gaps_between_far_ones() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let new = "a\nB\nc\nd\ne\nf\ng\nh\ni\nJ\n";
        assert_eq!(
            shown(&between(old, new, 1)),
            ["1 a", "2-b", "2+B", "3 c", "⋮", "9 i", "10-j", "10+J"]
        );
    }

    #[test]
    fn keeps_lines_the_texts_share_in_the_middle() {
        let rows = between("one\ntwo\nthree\n", "zero\none\nthree\nfour\n", 0);
        assert_eq!(shown(&rows), ["1+zero", "⋮", "2-two", "⋮", "4+four"]);
    }

    #[test]
    fn a_new_file_is_its_first_lines_added() {
        assert_eq!(shown(&created("x\ny\n")), ["1+x", "2+y"]);
    }

    #[test]
    fn long_diffs_end_with_a_count() {
        let rows = created("1\n2\n3\n4\n");
        let lines = render(Painter::plain(), &rows, 2);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[2], "│ … 2 more lines");
        assert!(lines[0].starts_with("│    1 +1"));
    }
}
