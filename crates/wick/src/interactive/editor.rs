//! The input line: text, cursor and history. No terminal code, so it is tested directly.

use std::io::Write as _;
use std::path::PathBuf;

/// Entries kept of the input history; the file is cut back to this once it holds twice as many.
const HISTORY_KEPT: usize = 1000;

/// One line of input that can hold pasted newlines. The cursor counts characters, not bytes.
#[derive(Debug, Default)]
pub struct Editor {
    text: Vec<char>,
    cursor: usize,
    history: Vec<String>,
    browsing: Option<usize>,
    draft: String,
    search: Option<Search>,
    history_file: Option<PathBuf>,
    killed: String,
}

/// Ctrl+R: the text typed so far and the history entry it matched.
#[derive(Debug, Default)]
struct Search {
    query: String,
    found: Option<usize>,
}

impl Editor {
    /// An editor whose history is loaded from `file`, one JSON string per line, and appended to
    /// on every submit.
    pub fn with_history(file: PathBuf) -> Self {
        let mut history: Vec<String> = std::fs::read_to_string(&file)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let grown = history.len() > HISTORY_KEPT * 2;
        history.drain(..history.len().saturating_sub(HISTORY_KEPT));
        if grown {
            let lines: String = history
                .iter()
                .filter_map(|entry| serde_json::to_string(entry).ok())
                .map(|line| line + "\n")
                .collect();
            let _ = std::fs::write(&file, lines);
        }
        Self {
            history,
            history_file: Some(file),
            ..Self::default()
        }
    }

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
        self.kill(start, self.cursor);
    }

    pub fn delete_to_start(&mut self) {
        self.kill(0, self.cursor);
    }

    pub fn delete_to_end(&mut self) {
        self.kill(self.cursor, self.text.len());
    }

    pub fn delete_word_after(&mut self) {
        let end = self.word_end();
        self.kill(self.cursor, end);
    }

    /// Ctrl+Y: puts back the text the last Ctrl+K, Ctrl+U, Ctrl+W or Alt+D took out.
    pub fn yank(&mut self) {
        let killed = self.killed.clone();
        self.insert(&killed);
    }

    /// Enter after a `\`: the backslash turns into a newline, as in a shell.
    pub fn newline_after_backslash(&mut self) -> bool {
        if self.cursor == 0 || self.text[self.cursor - 1] != '\\' {
            return false;
        }
        self.text[self.cursor - 1] = '\n';
        true
    }

    fn kill(&mut self, start: usize, end: usize) {
        if start < end {
            self.killed = self.text.drain(start..end).collect();
            self.cursor = start;
        }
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
        self.cursor = self.word_end();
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
            self.save(&text);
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

    pub fn is_searching(&self) -> bool {
        self.search.is_some()
    }

    /// The search query and the entry it found, for showing in place of the input.
    pub fn search_view(&self) -> Option<(String, String)> {
        let search = self.search.as_ref()?;
        let found = search
            .found
            .and_then(|index| self.history.get(index))
            .cloned()
            .unwrap_or_default();
        Some((search.query.clone(), found))
    }

    /// Starts a search, or looks further back when one is running.
    pub fn search_back(&mut self) {
        match &self.search {
            None => self.search = Some(Search::default()),
            Some(search) => {
                let before = search.found.unwrap_or(self.history.len());
                self.find_before(before);
            }
        }
    }

    pub fn search_type(&mut self, text: &str) {
        if let Some(search) = &mut self.search {
            search.query.push_str(text);
            self.find_before(self.history.len());
        }
    }

    pub fn search_backspace(&mut self) {
        if let Some(search) = &mut self.search {
            search.query.pop();
            self.find_before(self.history.len());
        }
    }

    /// Ends the search; `keep` puts the found entry into the input.
    pub fn search_end(&mut self, keep: bool) {
        let Some(search) = self.search.take() else {
            return;
        };
        if let Some(found) = search.found.filter(|_| keep) {
            let entry = self.history[found].clone();
            self.replace(&entry);
        }
    }

    fn find_before(&mut self, before: usize) {
        let Some(search) = &mut self.search else {
            return;
        };
        if search.query.is_empty() {
            search.found = None;
            return;
        }
        let found = self.history[..before.min(self.history.len())]
            .iter()
            .rposition(|entry| entry.contains(&search.query));
        if found.is_some() || before == self.history.len() {
            search.found = found;
        }
    }

    fn save(&self, entry: &str) {
        let Some(file) = &self.history_file else {
            return;
        };
        if let Some(folder) = file.parent() {
            let _ = std::fs::create_dir_all(folder);
        }
        let Ok(line) = serde_json::to_string(entry) else {
            return;
        };
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(file)
            .and_then(|mut opened| writeln!(opened, "{line}"));
    }

    fn replace(&mut self, text: &str) {
        self.text = text.chars().collect();
        self.cursor = self.text.len();
    }

    fn word_end(&self) -> usize {
        let mut position = self.cursor;
        while position < self.text.len() && self.text[position].is_whitespace() {
            position += 1;
        }
        while position < self.text.len() && !self.text[position].is_whitespace() {
            position += 1;
        }
        position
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
    fn search_finds_newest_match_then_older_ones() {
        let mut editor = Editor::default();
        for line in ["fix calc", "run tests", "fix readme"] {
            editor.insert(line);
            editor.submit();
        }
        editor.search_back();
        editor.search_type("fix");
        assert_eq!(editor.search_view().unwrap().1, "fix readme");
        editor.search_back();
        assert_eq!(editor.search_view().unwrap().1, "fix calc");
        editor.search_back();
        assert_eq!(editor.search_view().unwrap().1, "fix calc");
        editor.search_end(true);
        assert_eq!(editor.text(), "fix calc");
        assert!(!editor.is_searching());
    }

    #[test]
    fn history_survives_a_restart_in_the_same_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("history/project.jsonl");
        let mut editor = Editor::with_history(file.clone());
        editor.insert("first\nwith a newline");
        editor.submit();
        editor.insert("second");
        editor.submit();
        let mut reopened = Editor::with_history(file);
        reopened.history_back();
        assert_eq!(reopened.text(), "second");
        reopened.history_back();
        assert_eq!(reopened.text(), "first\nwith a newline");
    }

    #[test]
    fn killed_text_comes_back_with_yank() {
        let mut editor = Editor::default();
        editor.insert("one two three");
        editor.home();
        editor.delete_word_after();
        assert_eq!(editor.text(), " two three");
        editor.word_right();
        editor.delete_to_end();
        assert_eq!(editor.text(), " two");
        editor.home();
        editor.yank();
        assert_eq!(editor.text(), " three two");
    }

    #[test]
    fn backslash_before_enter_becomes_a_newline() {
        let mut editor = Editor::default();
        editor.insert("first\\");
        assert!(editor.newline_after_backslash());
        editor.insert("second");
        assert_eq!(editor.text(), "first\nsecond");
        assert!(!editor.newline_after_backslash());
    }

    #[test]
    fn pasted_carriage_returns_are_dropped() {
        let mut editor = Editor::default();
        editor.insert("a\r\nb");
        assert_eq!(editor.text(), "a\nb");
        assert_eq!(editor.cursor(), 3);
    }
}
