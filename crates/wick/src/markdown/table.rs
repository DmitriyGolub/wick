//! Markdown tables: rows held until the table ends, then lined up, or a list when too wide.

use super::{Look, Markdown, paint_spans, plain_spans, spans, text_width};
use crate::style::{Color, Painter};

const COLUMN_GAP: &str = "  ";

pub fn table_row(line: &str) -> Option<Vec<String>> {
    let inner = line.trim().strip_prefix('|')?;
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    Some(
        inner
            .split('|')
            .map(|cell| cell.trim().to_owned())
            .collect(),
    )
}

pub fn is_separator(cells: &[String]) -> bool {
    cells.iter().all(|cell| {
        !cell.is_empty()
            && cell
                .chars()
                .all(|character| matches!(character, '-' | ':' | ' '))
    })
}

/// Columns lined up, the header bold over a rule. A table too wide for the screen becomes one
/// list item per row, `header: value` pairs, so nothing is cut.
pub fn draw_table(painter: Painter, rows: &[Vec<String>], width: usize) -> Vec<String> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let cell_width = |cell: &str| text_width(&plain_spans(cell));
    let widths: Vec<usize> = (0..columns)
        .map(|column| {
            rows.iter()
                .filter_map(|row| row.get(column))
                .map(|cell| cell_width(cell))
                .max()
                .unwrap_or(0)
        })
        .collect();
    let total = widths.iter().sum::<usize>() + COLUMN_GAP.len() * columns.saturating_sub(1);
    if total > width {
        return table_as_list(painter, rows, width);
    }
    let mut lines = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let look = if index == 0 { Look::Bold } else { Look::Plain };
        let cells: Vec<String> = widths
            .iter()
            .enumerate()
            .map(|(column, size)| {
                let cell = row.get(column).map_or("", String::as_str);
                let padding = " ".repeat(size - cell_width(cell));
                format!("{}{padding}", paint_spans(painter, &spans(cell, look)))
            })
            .collect();
        lines.push(cells.join(COLUMN_GAP).trim_end().to_owned());
        if index == 0 && rows.len() > 1 {
            lines.push(painter.paint(Color::Stem, &"─".repeat(total)));
        }
    }
    lines
}

fn table_as_list(painter: Painter, rows: &[Vec<String>], width: usize) -> Vec<String> {
    let Some((header, body)) = rows.split_first() else {
        return Vec::new();
    };
    let mut lines = Vec::new();
    for row in body {
        let pairs: Vec<String> = row
            .iter()
            .enumerate()
            .map(|(column, cell)| match header.get(column) {
                Some(name) if !name.is_empty() => format!("**{name}:** {cell}"),
                _ => cell.clone(),
            })
            .collect();
        let item = format!("- {}", pairs.join(" · "));
        lines.extend(Markdown::default().text_line(painter, &item, width));
    }
    lines
}
