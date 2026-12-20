//! The bottom of the terminal that wick redraws: everything finished goes above it into the
//! normal scrollback, so the terminal's own scrolling, search and copy keep working.

use std::io::{Stdout, Write};

use crossterm::cursor::{MoveToColumn, MoveUp};
use crossterm::queue;
use crossterm::terminal::{Clear, ClearType};
use unicode_width::UnicodeWidthChar;

/// What to draw at the bottom and where the cursor goes.
#[derive(Debug, Default)]
pub struct Live {
    pub lines: Vec<String>,
    pub cursor_row: usize,
    pub cursor_column: usize,
}

/// Frames are built in memory and written at once, so the terminal never shows half of one.
pub struct Screen {
    out: Stdout,
    frame: Vec<u8>,
    cursor_row: usize,
}

impl Screen {
    pub fn new() -> Self {
        Self {
            out: std::io::stdout(),
            frame: Vec::new(),
            cursor_row: 0,
        }
    }

    /// Prints finished lines above the live area, then draws the live area under them.
    pub fn draw(&mut self, finished: &[String], live: &Live) {
        let width = terminal_width();
        let _ = queue!(self.frame, MoveToColumn(0));
        if self.cursor_row > 0 {
            let _ = queue!(self.frame, MoveUp(to_u16(self.cursor_row)));
        }
        let _ = queue!(self.frame, Clear(ClearType::FromCursorDown));
        for line in finished {
            let _ = write!(self.frame, "{line}\x1b[0m\r\n");
        }
        for (index, line) in live.lines.iter().enumerate() {
            let _ = write!(self.frame, "{}", fit(line, width));
            if index + 1 < live.lines.len() {
                let _ = write!(self.frame, "\r\n");
            }
        }
        let below = live.lines.len().saturating_sub(live.cursor_row + 1);
        if below > 0 {
            let _ = queue!(self.frame, MoveUp(to_u16(below)));
        }
        let _ = queue!(
            self.frame,
            MoveToColumn(to_u16(live.cursor_column.min(width.saturating_sub(1))))
        );
        let _ = self.out.write_all(&self.frame);
        let _ = self.out.flush();
        self.frame.clear();
        self.cursor_row = live.cursor_row;
    }

    /// Removes the live area before leaving, so the shell prompt starts on a clean line.
    pub fn close(&mut self) {
        let _ = queue!(self.frame, MoveToColumn(0));
        if self.cursor_row > 0 {
            let _ = queue!(self.frame, MoveUp(to_u16(self.cursor_row)));
        }
        let _ = queue!(self.frame, Clear(ClearType::FromCursorDown));
        let _ = self.out.write_all(&self.frame);
        let _ = self.out.flush();
        self.frame.clear();
        self.cursor_row = 0;
    }
}

pub fn terminal_width() -> usize {
    crossterm::terminal::size().map_or(80, |(columns, _)| usize::from(columns.max(20)))
}

fn to_u16(value: usize) -> u16 {
    u16::try_from(value).unwrap_or(u16::MAX)
}

/// Cuts a line with color codes to `width` visible columns so the live area never wraps.
pub fn fit(line: &str, width: usize) -> String {
    let mut output = String::with_capacity(line.len());
    let mut used = 0;
    let mut characters = line.chars().peekable();
    while let Some(character) = characters.next() {
        if character == '\x1b' {
            output.push(character);
            for code in characters.by_ref() {
                output.push(code);
                if code.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        let character_width = character.width().unwrap_or(0);
        if used + character_width > width.saturating_sub(1) {
            output.push('…');
            break;
        }
        used += character_width;
        output.push(character);
    }
    output.push_str("\x1b[0m");
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Visible width of text without color codes.
    pub fn visible_width(text: &str) -> usize {
        let mut width = 0;
        let mut in_escape = false;
        for character in text.chars() {
            if character == '\x1b' {
                in_escape = true;
            } else if in_escape {
                in_escape = !character.is_ascii_alphabetic();
            } else {
                width += character.width().unwrap_or(0);
            }
        }
        width
    }

    #[test]
    fn cuts_by_visible_width_and_keeps_colors() {
        let line = "\x1b[38;5;150mпривет\x1b[0m мир";
        assert_eq!(visible_width(line), 10);
        let cut = fit(line, 5);
        assert_eq!(visible_width(&cut), 5);
        assert!(cut.starts_with("\x1b[38;5;150mприв…"));
    }

    #[test]
    fn wide_characters_count_twice() {
        assert_eq!(visible_width("修复"), 4);
        assert_eq!(visible_width(&fit("修复测试", 4)), 3);
    }
}
