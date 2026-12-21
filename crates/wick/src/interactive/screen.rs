//! The bottom of the terminal that wick redraws: everything finished goes above it into the
//! normal scrollback, so the terminal's own scrolling, search and copy keep working.

use std::io::{Stdout, Write};

use crossterm::cursor::{MoveTo, MoveToColumn, MoveUp};
use crossterm::queue;
use crossterm::terminal::{Clear, ClearType};
use unicode_width::UnicodeWidthChar;

/// Synchronized output (DEC mode 2026): the terminal shows a frame whole, without flicker;
/// terminals without it ignore the marks.
const SYNC_BEGIN: &[u8] = b"\x1b[?2026h";
const SYNC_END: &[u8] = b"\x1b[?2026l";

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
    drawn_widths: Vec<usize>,
    drawn_cursor: (usize, usize),
    drawn_lines: Vec<String>,
    drawn_width: usize,
}

impl Screen {
    pub fn new() -> Self {
        Self {
            out: std::io::stdout(),
            frame: Vec::new(),
            drawn_widths: Vec::new(),
            drawn_cursor: (0, 0),
            drawn_lines: Vec::new(),
            drawn_width: 0,
        }
    }

    /// Prints finished lines above the live area, then draws the live area under them.
    pub fn draw(&mut self, finished: &[String], live: &Live) {
        let width = terminal_width();
        let unchanged = finished.is_empty()
            && width == self.drawn_width
            && live.lines == self.drawn_lines
            && (
                live.cursor_row,
                live.cursor_column.min(width.saturating_sub(1)),
            ) == self.drawn_cursor;
        if unchanged {
            return;
        }
        live.lines.clone_into(&mut self.drawn_lines);
        self.drawn_width = width;
        self.frame.extend_from_slice(SYNC_BEGIN);
        self.erase(width);
        write_finished(&mut self.frame, finished);
        self.drawn_widths.clear();
        for (index, line) in live.lines.iter().enumerate() {
            let line = fit(line, width);
            self.drawn_widths.push(visible_width(&line));
            let _ = write!(self.frame, "{line}");
            if index + 1 < live.lines.len() {
                let _ = write!(self.frame, "\r\n");
            }
        }
        let below = live.lines.len().saturating_sub(live.cursor_row + 1);
        if below > 0 {
            let _ = queue!(self.frame, MoveUp(to_u16(below)));
        }
        let column = live.cursor_column.min(width.saturating_sub(1));
        let _ = queue!(self.frame, MoveToColumn(to_u16(column)));
        self.frame.extend_from_slice(SYNC_END);
        let _ = self.out.write_all(&self.frame);
        let _ = self.out.flush();
        self.frame.clear();
        self.drawn_cursor = (live.cursor_row, column);
    }

    /// Removes the live area before leaving, so the shell prompt starts on a clean line.
    pub fn close(&mut self) {
        self.erase(terminal_width());
        self.write_and_forget();
    }

    /// Ctrl+L: clears the visible screen; the next frame draws the live area at the top.
    pub fn clear(&mut self) {
        let _ = queue!(self.frame, Clear(ClearType::All), MoveTo(0, 0));
        self.write_and_forget();
    }

    /// `/clear`: empties the screen and the scrollback, as a new conversation starts.
    pub fn wipe(&mut self) {
        let _ = queue!(
            self.frame,
            Clear(ClearType::All),
            Clear(ClearType::Purge),
            MoveTo(0, 0)
        );
        self.write_and_forget();
    }

    /// Sends the frame and forgets the live area, so the next frame draws it anew.
    fn write_and_forget(&mut self) {
        let _ = self.out.write_all(&self.frame);
        let _ = self.out.flush();
        self.frame.clear();
        self.drawn_widths.clear();
        self.drawn_lines.clear();
        self.drawn_cursor = (0, 0);
    }

    /// Goes back to the top of the last live area and clears it. After the window narrowed, the
    /// terminal has rewrapped those lines, so they are counted at the new width.
    fn erase(&mut self, width: usize) {
        let (row, column) = self.drawn_cursor;
        let above = rows_above(&self.drawn_widths, row, column, width);
        let _ = queue!(self.frame, MoveToColumn(0));
        if above > 0 {
            let _ = queue!(self.frame, MoveUp(to_u16(above)));
        }
        let _ = queue!(self.frame, Clear(ClearType::FromCursorDown));
    }
}

/// Lines for the scrollback, each ended with CR LF: in raw mode a bare LF only moves down, so a
/// line with a newline inside would step to the right.
fn write_finished(frame: &mut Vec<u8>, finished: &[String]) {
    for line in finished.iter().flat_map(|line| line.split('\n')) {
        let line = line.replace('\r', "");
        let _ = write!(frame, "{line}\x1b[0m\r\n");
    }
}

fn rows_above(widths: &[usize], cursor_row: usize, cursor_column: usize, width: usize) -> usize {
    let width = width.max(1);
    let lines: usize = widths
        .iter()
        .take(cursor_row)
        .map(|line| line.saturating_sub(1) / width + 1)
        .sum();
    lines + cursor_column / width
}

pub fn terminal_width() -> usize {
    crossterm::terminal::size().map_or(80, |(columns, _)| usize::from(columns.max(20)))
}

pub fn terminal_height() -> usize {
    crossterm::terminal::size().map_or(24, |(_, rows)| usize::from(rows.max(5)))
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
        let character = if character.is_control() {
            ' '
        } else {
            character
        };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_by_visible_width_and_keeps_colors() {
        let line = "\x1b[38;5;150mпривет\x1b[0m мир";
        assert_eq!(visible_width(line), 10);
        let cut = fit(line, 5);
        assert_eq!(visible_width(&cut), 5);
        assert!(cut.starts_with("\x1b[38;5;150mприв…"));
    }

    #[test]
    fn counts_rewrapped_rows_after_the_window_narrowed() {
        assert_eq!(rows_above(&[79, 79, 10], 2, 5, 80), 2);
        assert_eq!(rows_above(&[79, 79, 10], 2, 5, 40), 4);
        assert_eq!(rows_above(&[0, 79], 1, 50, 40), 2);
    }

    #[test]
    fn every_line_ends_with_a_carriage_return() {
        let mut frame = Vec::new();
        write_finished(&mut frame, &["one\ntwo\r\n".into(), String::new()]);
        assert_eq!(
            String::from_utf8(frame).unwrap(),
            "one\x1b[0m\r\ntwo\x1b[0m\r\n\x1b[0m\r\n\x1b[0m\r\n"
        );
        assert_eq!(fit("a\nb", 10), "a b\x1b[0m");
    }

    #[test]
    fn wide_characters_count_twice() {
        assert_eq!(visible_width("修复"), 4);
        assert_eq!(visible_width(&fit("修复测试", 4)), 3);
    }
}
