//! Tables become markdown tables; one-row or one-column layout tables become plain lines.

use super::{Renderer, Table};

impl Renderer {
    pub(super) fn table_start(&mut self, name: &str) {
        if name == "table" {
            if let Some(table) = &mut self.table {
                table.depth += 1;
            } else {
                self.block(2);
                self.table = Some(Table {
                    depth: 1,
                    ..Table::default()
                });
            }
            return;
        }
        if !self.in_outer_table() {
            return;
        }
        self.close_cell();
        let output_length = self.output.len();
        if let Some(table) = &mut self.table {
            if name == "tr" || table.rows.is_empty() {
                table.rows.push(Vec::new());
            }
            if name != "tr" {
                table.cell = Some(output_length);
            }
        }
    }

    pub(super) fn table_end(&mut self, name: &str) {
        if name != "table" {
            if self.in_outer_table() {
                self.close_cell();
            }
            return;
        }
        if let Some(table) = &mut self.table
            && table.depth > 1
        {
            table.depth -= 1;
            return;
        }
        self.close_cell();
        if let Some(table) = self.table.take() {
            self.render_table(table.rows);
        }
    }

    fn in_outer_table(&self) -> bool {
        self.table.as_ref().is_some_and(|table| table.depth == 1)
    }

    fn close_cell(&mut self) {
        let Some(table) = &mut self.table else {
            return;
        };
        let Some(start) = table.cell.take() else {
            return;
        };
        let start = start.min(self.output.len());
        let text = self.output.split_off(start);
        let cell = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace('|', "\\|");
        if let Some(row) = table.rows.last_mut() {
            row.push(cell);
        }
    }

    fn render_table(&mut self, rows: Vec<Vec<String>>) {
        let rows: Vec<Vec<String>> = rows
            .into_iter()
            .filter(|row| row.iter().any(|cell| !cell.is_empty()))
            .collect();
        let columns = rows.iter().map(Vec::len).max().unwrap_or(0);
        if rows.is_empty() {
            return;
        }
        self.block(2);
        if columns < 2 || rows.len() < 2 {
            for row in &rows {
                self.output.push_str(row.join(" ").trim());
                self.output.push('\n');
            }
        } else {
            for (index, row) in rows.iter().enumerate() {
                self.output.push_str(&table_row(row, columns));
                if index == 0 {
                    self.output
                        .push_str(&table_row(&vec!["---".into(); columns], columns));
                }
            }
        }
        self.block(2);
    }
}

fn table_row(row: &[String], columns: usize) -> String {
    let mut line = String::from("|");
    for column in 0..columns {
        line.push(' ');
        line.push_str(row.get(column).map_or("", String::as_str));
        line.push_str(" |");
    }
    line.push('\n');
    line
}
