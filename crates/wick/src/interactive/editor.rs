//! The input line: text, cursor and history. No terminal code, so it is tested directly.

use std::io::Write as _;
use std::path::PathBuf;

/// A paste longer than this, in characters or lines, shows as one `[Pasted …]` placeholder until
/// the input is sent; Codex collapses pastes over 1000 characters.
const PASTE_COLLAPSE_CHARACTERS: usize = 1000;
const PASTE_COLLAPSE_LINES: usize = 10;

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
    pastes: Vec<(String, String)>,
    undo: Vec<undo::Snapshot>,
    last_edit: Option<undo::Edit>,
    vim: vim::Vim,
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
        let typed = text.chars().count() == 1;
        self.remember(if typed {
            undo::Edit::Typing
        } else {
            undo::Edit::Other
        });
        for character in text.chars().filter(|character| *character != '\r') {
            self.text.insert(self.cursor, character);
            self.cursor += 1;
        }
        if text.chars().all(char::is_whitespace) {
            self.last_edit = None;
        }
    }

    /// Inserts pasted text; a long paste goes in as a placeholder that `submit` expands.
    pub fn paste(&mut self, text: &str) {
        let text = text.replace('\r', "");
        let lines = text.lines().count();
        if text.chars().count() <= PASTE_COLLAPSE_CHARACTERS && lines <= PASTE_COLLAPSE_LINES {
            self.insert(&text);
            return;
        }
        let mut placeholder = if lines > 1 {
            format!("[Pasted {lines} lines]")
        } else {
            format!("[Pasted {} characters]", text.chars().count())
        };
        let taken = |name: &String| self.pastes.iter().any(|(known, _)| known == name);
        if taken(&placeholder) {
            let base = placeholder.trim_end_matches(']').to_owned();
            placeholder = format!("{base} #{}]", self.pastes.len() + 1);
        }
        self.insert(&placeholder);
        self.pastes.push((placeholder, text));
    }

    /// The text with every paste placeholder still in it replaced by what was pasted.
    pub fn expanded(&self) -> String {
        let mut text = self.text();
        for (placeholder, pasted) in &self.pastes {
            text = text.replacen(placeholder.as_str(), pasted, 1);
        }
        text
    }

    pub fn backspace(&mut self) {
        self.remember(undo::Edit::Erasing);
        let before: String = self.text[..self.cursor].iter().collect();
        if let Some((placeholder, _)) = self
            .pastes
            .iter()
            .find(|(placeholder, _)| before.ends_with(placeholder.as_str()))
        {
            let start = self.cursor - placeholder.chars().count();
            self.text.drain(start..self.cursor);
            self.cursor = start;
            return;
        }
        if self.cursor > 0 {
            self.cursor -= 1;
            self.text.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        self.remember(undo::Edit::Erasing);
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
            self.remember(undo::Edit::Other);
            self.killed = self.text.drain(start..end).collect();
            self.cursor = start;
        }
    }

    /// The text from the last whitespace before the cursor up to the cursor.
    pub fn word_before_cursor(&self) -> String {
        let start = self.text[..self.cursor]
            .iter()
            .rposition(|character| character.is_whitespace())
            .map_or(0, |space| space + 1);
        self.text[start..self.cursor].iter().collect()
    }

    /// Puts `text` in place of `word_before_cursor`.
    pub fn replace_word_before_cursor(&mut self, text: &str) {
        let start = self.cursor - self.word_before_cursor().chars().count();
        self.remember(undo::Edit::Other);
        self.text.drain(start..self.cursor);
        self.cursor = start;
        self.insert(text);
    }

    pub fn left(&mut self) {
        self.last_edit = None;
        self.cursor = self.cursor.saturating_sub(1);
    }

    pub fn right(&mut self) {
        self.last_edit = None;
        self.cursor = (self.cursor + 1).min(self.text.len());
    }

    pub fn home(&mut self) {
        self.last_edit = None;
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.last_edit = None;
        self.cursor = self.text.len();
    }

    pub fn word_left(&mut self) {
        self.last_edit = None;
        self.cursor = self.word_start();
    }

    pub fn word_right(&mut self) {
        self.last_edit = None;
        self.cursor = self.word_end();
    }

    pub fn clear(&mut self) {
        self.remember(undo::Edit::Other);
        self.pastes.clear();
        self.text.clear();
        self.cursor = 0;
        self.browsing = None;
    }

    /// Takes the text out, pastes expanded, and remembers it in the history, skipping repeats.
    pub fn submit(&mut self) -> String {
        let text = self.expanded();
        if !text.trim().is_empty() && self.history.last() != Some(&text) {
            self.history.push(text.clone());
            self.save(&text);
        }
        self.clear();
        self.undo.clear();
        text
    }

    /// Ctrl+C or Esc Esc on a draft: clears it, keeping it in this session's history so ↑ brings
    /// it back; the history file does not get it.
    pub fn clear_to_history(&mut self) {
        let text = self.expanded();
        if !text.trim().is_empty() && self.history.last() != Some(&text) {
            self.history.push(text);
        }
        self.clear();
    }

    /// Puts `text` before what is typed, on its own line, with the cursor at the end.
    pub fn put_before(&mut self, text: &str) {
        let typed = self.text();
        if typed.is_empty() {
            self.replace(text);
        } else {
            self.replace(&format!("{text}\n{typed}"));
        }
    }

    /// Whether the cursor is on the first line, where ↑ leaves the text.
    pub fn on_first_line(&self) -> bool {
        self.line_start(self.cursor) == 0
    }

    /// Up in text of several lines: the same column one line higher; false on the first line.
    pub fn line_up(&mut self) -> bool {
        let start = self.line_start(self.cursor);
        if start == 0 {
            return false;
        }
        let column = self.cursor - start;
        let previous = self.line_start(start - 1);
        self.cursor = previous + column.min(start - 1 - previous);
        true
    }

    /// Down in text of several lines; false on the last line.
    pub fn line_down(&mut self) -> bool {
        let Some(end) = self.text[self.cursor..]
            .iter()
            .position(|character| *character == '\n')
            .map(|offset| self.cursor + offset)
        else {
            return false;
        };
        let column = self.cursor - self.line_start(self.cursor);
        let next_end = self.text[end + 1..]
            .iter()
            .position(|character| *character == '\n')
            .map_or(self.text.len(), |offset| end + 1 + offset);
        self.cursor = (end + 1 + column).min(next_end);
        true
    }

    fn line_start(&self, position: usize) -> usize {
        self.text[..position]
            .iter()
            .rposition(|character| *character == '\n')
            .map_or(0, |newline| newline + 1)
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
        self.remember(undo::Edit::Other);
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
mod tests;
mod undo;
mod vim;
