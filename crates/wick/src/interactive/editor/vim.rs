//! Vim keys for the input, on with `/vim`: Esc leaves insert mode for normal mode, where
//! letters move and edit instead of typing. Enter sends from either mode and comes back in
//! insert mode.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::Editor;

/// Whether vim keys are on, the mode, and an operator waiting for its motion.
#[derive(Debug, Default)]
pub(super) struct Vim {
    on: bool,
    normal: bool,
    operator: Option<char>,
}

impl Editor {
    pub fn set_vim(&mut self, on: bool) {
        self.vim = Vim {
            on,
            ..Vim::default()
        };
    }

    pub fn vim_on(&self) -> bool {
        self.vim.on
    }

    /// In normal mode, where letters are commands.
    pub fn vim_normal(&self) -> bool {
        self.vim.on && self.vim.normal
    }

    /// Handles `key` as vim does; false when the key is left to the usual editing.
    pub fn vim_key(&mut self, key: &KeyEvent) -> bool {
        let plain = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if !self.vim.on || !plain {
            return false;
        }
        if !self.vim.normal {
            if key.code == KeyCode::Esc && !self.text.is_empty() {
                self.vim.normal = true;
                self.cursor = self.cursor.saturating_sub(1);
                return true;
            }
            return false;
        }
        match key.code {
            KeyCode::Enter => {
                self.vim.normal = false;
                false
            }
            KeyCode::Esc => {
                let waiting = self.vim.operator.take().is_some();
                waiting || !self.text.is_empty()
            }
            KeyCode::Char(letter) => {
                self.normal_key(letter);
                true
            }
            _ => false,
        }
    }

    fn normal_key(&mut self, letter: char) {
        if let Some(operator) = self.vim.operator.take() {
            self.operate(operator, letter);
            return;
        }
        match letter {
            'h' => self.left(),
            'l' => self.cursor = (self.cursor + 1).min(self.last_column()),
            'j' => {
                if !self.line_down() {
                    self.history_forward();
                }
            }
            'k' => {
                if !self.line_up() {
                    self.history_back();
                }
            }
            'w' => self.cursor = self.next_word_start(),
            'b' => self.word_left(),
            'e' => self.cursor = self.word_end_inclusive(),
            '0' | '^' => self.cursor = self.line_start(self.cursor),
            '$' => {
                self.cursor = self
                    .line_end()
                    .saturating_sub(1)
                    .max(self.line_start(self.cursor));
            }
            'x' => self.delete(),
            'D' => self.kill(self.cursor, self.line_end()),
            'p' => self.paste_after(),
            'u' => self.undo(),
            'd' | 'c' => self.vim.operator = Some(letter),
            'i' => self.vim.normal = false,
            'a' => self.insert_at((self.cursor + 1).min(self.text.len())),
            'A' => self.insert_at(self.line_end()),
            'I' => self.insert_at(self.line_start(self.cursor)),
            'o' => {
                self.insert_at(self.line_end());
                self.insert("\n");
            }
            'O' => {
                self.insert_at(self.line_start(self.cursor));
                self.insert("\n");
                self.cursor -= 1;
            }
            _ => {}
        }
    }

    /// `dd`, `dw`, `cw`, `cc`, `d$` and `c$`.
    fn operate(&mut self, operator: char, motion: char) {
        let (start, end) = match motion {
            'w' | 'e' if operator == 'c' => (self.cursor, self.word_end_inclusive() + 1),
            'w' => (self.cursor, self.next_word_start()),
            'e' => (self.cursor, self.word_end_inclusive() + 1),
            '$' => (self.cursor, self.line_end()),
            letter if letter == operator => self.whole_line(operator == 'd'),
            _ => return,
        };
        self.kill(start, end.min(self.text.len()));
        if operator == 'c' {
            self.vim.normal = false;
        } else {
            self.cursor = self.cursor.min(self.last_column());
        }
    }

    fn insert_at(&mut self, position: usize) {
        self.cursor = position;
        self.vim.normal = false;
    }

    fn paste_after(&mut self) {
        self.cursor = (self.cursor + 1).min(self.text.len());
        self.yank();
        self.cursor = self.cursor.saturating_sub(1);
    }

    /// The current line; with its newline when it is deleted rather than changed.
    fn whole_line(&self, with_newline: bool) -> (usize, usize) {
        let start = self.line_start(self.cursor);
        let end = self.line_end();
        if with_newline && end < self.text.len() {
            (start, end + 1)
        } else if with_newline && start > 0 {
            (start - 1, end)
        } else {
            (start, end)
        }
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .iter()
            .position(|character| *character == '\n')
            .map_or(self.text.len(), |offset| self.cursor + offset)
    }

    fn last_column(&self) -> usize {
        self.line_end()
            .saturating_sub(1)
            .max(self.line_start(self.cursor))
    }

    fn next_word_start(&self) -> usize {
        let mut position = self.cursor;
        while position < self.text.len() && !self.text[position].is_whitespace() {
            position += 1;
        }
        while position < self.text.len() && self.text[position].is_whitespace() {
            position += 1;
        }
        position
    }

    fn word_end_inclusive(&self) -> usize {
        let mut position = self.cursor + 1;
        while position < self.text.len() && self.text[position].is_whitespace() {
            position += 1;
        }
        while position + 1 < self.text.len() && !self.text[position + 1].is_whitespace() {
            position += 1;
        }
        position.min(self.text.len().saturating_sub(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(editor: &mut Editor, keys: &str) {
        for letter in keys.chars() {
            let code = if letter == '\u{1b}' {
                KeyCode::Esc
            } else {
                KeyCode::Char(letter)
            };
            if !editor.vim_key(&KeyEvent::new(code, KeyModifiers::NONE)) {
                editor.insert(&letter.to_string());
            }
        }
    }

    fn typed(keys: &str) -> Editor {
        let mut editor = Editor::default();
        editor.set_vim(true);
        press(&mut editor, keys);
        editor
    }

    #[test]
    fn insert_mode_types_and_escape_enters_normal_mode() {
        let editor = typed("hello world\u{1b}");
        assert_eq!(editor.text(), "hello world");
        assert!(editor.vim_normal());
        assert_eq!(editor.cursor(), 10);
    }

    #[test]
    fn motions_move_by_letters_words_and_line_ends() {
        let mut editor = typed("one two three\u{1b}0");
        assert_eq!(editor.cursor(), 0);
        press(&mut editor, "w");
        assert_eq!(editor.cursor(), 4);
        press(&mut editor, "e");
        assert_eq!(editor.cursor(), 6);
        press(&mut editor, "b");
        assert_eq!(editor.cursor(), 4);
        press(&mut editor, "$");
        assert_eq!(editor.cursor(), 12);
        press(&mut editor, "hh0l");
        assert_eq!(editor.cursor(), 1);
    }

    #[test]
    fn operators_delete_and_change() {
        let mut editor = typed("one two three\u{1b}0dw");
        assert_eq!(editor.text(), "two three");
        press(&mut editor, "cwsix\u{1b}");
        assert_eq!(editor.text(), "six three");
        press(&mut editor, "0x");
        assert_eq!(editor.text(), "ix three");
        press(&mut editor, "dd");
        assert_eq!(editor.text(), "");
        assert!(editor.vim_normal());
    }

    #[test]
    fn insert_commands_place_the_cursor() {
        let mut editor = typed("middle\u{1b}Iat \u{1b}Aend\u{1b}");
        assert_eq!(editor.text(), "at middleend");
        press(&mut editor, "onext\u{1b}");
        assert_eq!(editor.text(), "at middleend\nnext");
        press(&mut editor, "kdd");
        assert_eq!(editor.text(), "next");
        press(&mut editor, "0ax\u{1b}");
        assert_eq!(editor.text(), "nxext");
    }
}
