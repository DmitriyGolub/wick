//! The input line: text, cursor and history. No terminal code, so it is tested directly.

/// One line of input that can hold pasted newlines. The cursor counts characters, not bytes.
#[derive(Debug, Default)]
pub struct Editor {
    text: Vec<char>,
    cursor: usize,
    history: Vec<String>,
    browsing: Option<usize>,
    draft: String,
}

impl Editor {
    pub fn text(&self) -> String {
        self.text.iter().collect()
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn insert(&mut self, text: &str) {
        for character in text.chars().filter(|character| *character != '\r') {
            self.text.insert(self.cursor, character);
            self.cursor += 1;
        }
    }

    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.text.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    pub fn delete_word_before(&mut self) {
        let start = self.word_start();
        self.text.drain(start..self.cursor);
        self.cursor = start;
    }

    pub fn delete_to_start(&mut self) {
        self.text.drain(..self.cursor);
        self.cursor = 0;
    }

    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.text.len());
    }

    pub fn home(&mut self) {
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.cursor = self.text.len();
    }

    pub fn word_left(&mut self) {
        self.cursor = self.word_start();
    }

    pub fn word_right(&mut self) {
        let mut position = self.cursor;
        while position < self.text.len() && self.text[position].is_whitespace() {
            position += 1;
        }
        while position < self.text.len() && !self.text[position].is_whitespace() {
            position += 1;
        }
        self.cursor = position;
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.browsing = None;
    }

    /// Takes the text out and remembers it in the history, skipping repeats.
    pub fn submit(&mut self) -> String {
        let text = self.text();
        if !text.trim().is_empty() && self.history.last() != Some(&text) {
            self.history.push(text.clone());
        }
        self.clear();
        text
    }

    pub fn history_back(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let index = match self.browsing {
            None => {
                self.draft = self.text();
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(index) => index - 1,
        };
        self.browsing = Some(index);
        self.replace(&self.history[index].clone());
    }

    pub fn history_forward(&mut self) {
        let Some(index) = self.browsing else {
            return;
        };
        if index + 1 < self.history.len() {
            self.browsing = Some(index + 1);
            self.replace(&self.history[index + 1].clone());
        } else {
            self.browsing = None;
            let draft = std::mem::take(&mut self.draft);
            self.replace(&draft);
        }
    }

    fn replace(&mut self, text: &str) {
        self.text = text.chars().collect();
        self.cursor = self.text.len();
    }

    fn word_start(&self) -> usize {
        let mut position = self.cursor;
        while position > 0 && self.text[position - 1].is_whitespace() {
            position -= 1;
        }
        while position > 0 && !self.text[position - 1].is_whitespace() {
            position -= 1;
        }
        position
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_in_the_middle_of_unicode_text() {
        let mut editor = Editor::default();
        editor.insert("привет мир");
        editor.word_left();
        editor.insert("новый ");
        assert_eq!(editor.text(), "привет новый мир");
        editor.end();
        editor.delete_word_before();
        assert_eq!(editor.text(), "привет новый ");
        editor.home();
        editor.delete();
        assert_eq!(editor.text(), "ривет новый ");
    }

    #[test]
    fn history_walks_back_and_returns_to_the_draft() {
        let mut editor = Editor::default();
        editor.insert("first");
        editor.submit();
        editor.insert("second");
        editor.submit();
        editor.submit();
        editor.insert("draft");
        editor.history_back();
        assert_eq!(editor.text(), "second");
        editor.history_back();
        editor.history_back();
        assert_eq!(editor.text(), "first");
        editor.history_forward();
        editor.history_forward();
        assert_eq!(editor.text(), "draft");
    }

    #[test]
    fn pasted_carriage_returns_are_dropped() {
        let mut editor = Editor::default();
        editor.insert("a\r\nb");
        assert_eq!(editor.text(), "a\nb");
        assert_eq!(editor.cursor(), 3);
    }
}
