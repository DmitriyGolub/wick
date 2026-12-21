//! Ctrl+_ or Alt+Z: the input as it was before the last word typed, run of erasing or cut.

use super::Editor;

/// Snapshots kept; older ones are dropped.
const UNDO_KEPT: usize = 50;

/// What a change to the text was, so a run of the same kind is undone as one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Edit {
    Typing,
    Erasing,
    Other,
}

#[derive(Debug, Clone)]
pub(super) struct Snapshot {
    text: Vec<char>,
    cursor: usize,
    pastes: Vec<(String, String)>,
}

impl Editor {
    /// Keeps the text as it is before a change, unless the change goes on a run of the same kind.
    pub(super) fn remember(&mut self, edit: Edit) {
        let continues = self.last_edit == Some(edit) && edit != Edit::Other;
        self.last_edit = Some(edit);
        let same = self
            .undo
            .last()
            .is_some_and(|snapshot| snapshot.text == self.text);
        if continues || same {
            return;
        }
        self.undo.push(Snapshot {
            text: self.text.clone(),
            cursor: self.cursor,
            pastes: self.pastes.clone(),
        });
        if self.undo.len() > UNDO_KEPT {
            self.undo.remove(0);
        }
    }

    /// Puts back the text before the last change; nothing when there is none.
    pub fn undo(&mut self) {
        self.last_edit = None;
        while let Some(snapshot) = self.undo.pop() {
            if snapshot.text != self.text {
                self.text = snapshot.text;
                self.cursor = snapshot.cursor.min(self.text.len());
                self.pastes = snapshot.pastes;
                self.browsing = None;
                return;
            }
        }
    }
}
