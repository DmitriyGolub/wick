//! A `/` command in the transcript: the line as typed, its name in the input's green, and what
//! it printed under a `⎿` branch, a blank line before and after.

use super::{Interface, commands, screen};
use crate::style::Color;

/// The mark under a command or a call that its result hangs from.
pub const BRANCH: &str = "⎿ ";

/// Where the echo of the running command is, and whether the scrollback ends in a blank line.
#[derive(Debug, Default)]
pub struct Echo {
    /// The command line as painted, for `/clear` to show it again on the cleared screen.
    pub line: String,
    /// The echo's index in the lines waiting to be printed, while its command runs.
    pub at: Option<usize>,
    /// Where the last line printed under the branch ends; the next `say` continues it.
    pub branch_end: Option<usize>,
    /// Something other than a blank line was printed last.
    pub printed: bool,
    /// A command waiting for an answer from elsewhere: its echo, and what the live area says
    /// meanwhile. The echo is printed with the answer.
    pub deferred: Option<(String, &'static str)>,
}

impl Interface {
    /// Runs a `/` line with its echo above what it prints. A bare command that opens a list
    /// is echoed by the pick, with its argument, and not at all when the list is closed.
    pub(super) fn run_command(&mut self, line: &str) {
        let name = line.split_whitespace().next().unwrap_or(line);
        let bare = !line.trim().contains(char::is_whitespace);
        let picks = bare && commands::find(name).is_some_and(|command| command.opens_list);
        let start = self.finished.len();
        self.blank_line();
        let mark = self.finished.len();
        self.echo_command(line);
        commands::run(self, line);
        let opened = self.completion.arguments.is_some() && !self.editor.text().is_empty();
        let waits = self.stream.echo.deferred.is_some();
        if (picks && opened || waits) && self.finished.len() == mark + 1 {
            self.finished.truncate(start);
        } else if self.finished.len() > mark {
            self.blank_line();
        }
        self.stream.echo.at = None;
        self.stream.echo.branch_end = None;
    }

    /// The command as typed: `›` and the arguments in the text color, the name in green.
    pub(super) fn echo_command(&mut self, command: &str) {
        let width = screen::terminal_width().saturating_sub(1);
        let flat = crate::text::fit(&command.replace('\n', " ↵ "), width.saturating_sub(2));
        let (name, rest) = flat
            .find(char::is_whitespace)
            .map_or((flat.as_str(), ""), |end| flat.split_at(end));
        let color = if self.runs_command(name) {
            Color::Leaf
        } else {
            Color::Dim
        };
        let line = format!("› {}{rest}", self.painter.paint(color, name));
        self.stream.echo.line.clone_from(&line);
        self.stream.echo.at = Some(self.finished.len());
        self.stream.echo.branch_end = None;
        self.finished.push(line);
    }

    /// Holds the running command's echo back until its answer comes; `waiting` shows meanwhile.
    pub(super) fn defer_echo(&mut self, waiting: &'static str) {
        self.stream.echo.deferred = Some((self.stream.echo.line.clone(), waiting));
    }

    /// Prints a held-back echo, then what `answer` prints under it.
    pub(super) fn answer_deferred(&mut self, answer: impl FnOnce(&mut Self)) {
        let Some((line, _)) = self.stream.echo.deferred.take() else {
            answer(self);
            return;
        };
        self.blank_line();
        self.stream.echo.at = Some(self.finished.len());
        self.stream.echo.branch_end = None;
        self.finished.push(line);
        answer(self);
        self.blank_line();
        self.stream.echo.at = None;
        self.stream.echo.branch_end = None;
    }

    /// The echo of the running command again, for `/clear` after it wiped the screen.
    pub(super) fn echo_again(&mut self) {
        let line = self.stream.echo.line.clone();
        self.stream.echo.at = Some(self.finished.len());
        self.stream.echo.branch_end = None;
        self.finished.push(line);
    }

    /// A blank line, unless the scrollback already ends in one.
    pub(super) fn blank_line(&mut self) {
        let printed = self
            .finished
            .last()
            .map_or(self.stream.echo.printed, |line| !line.is_empty());
        if printed {
            self.finished.push(String::new());
        }
    }

    /// Dim text indented under the transcript; under a command's echo, the first row hangs
    /// from `⎿` and the rest line up with it.
    pub(super) fn say(&mut self, text: &str) {
        let right_under = self
            .stream
            .echo
            .at
            .is_some_and(|at| at + 1 == self.finished.len());
        let under_echo = self.stream.echo.at.is_some() || self.stream.echo.branch_end.is_some();
        let indent = if under_echo { 4 } else { 2 };
        let room = screen::terminal_width().saturating_sub(indent + 1);
        let mut first = self.stream.echo.branch_end.is_none() && right_under;
        for row in text
            .split('\n')
            .flat_map(|line| crate::text::wrapped(line, room))
        {
            let lead = if first {
                format!("  {}", self.painter.paint(Color::Dim, BRANCH))
            } else {
                " ".repeat(indent)
            };
            if row.is_empty() {
                self.finished.push(String::new());
                continue;
            }
            first = false;
            let line = format!("{lead}{}", self.painter.paint(Color::Dim, &row));
            self.finished.push(line);
        }
        if under_echo {
            self.stream.echo.branch_end = Some(self.finished.len());
        }
    }

    /// Notes what the screen got last, so the next block knows whether to leave a blank line.
    pub(super) fn printed(&mut self, finished: &[String]) {
        if let Some(last) = finished.last() {
            self.stream.echo.printed = !last.is_empty();
        }
    }
}
