//! `/undo N`: the turns to take back are shown first, and go back only after a `y`. The
//! questions that wait for a key before something is changed or deleted live here too.

use crossterm::event::{KeyCode, KeyEvent};

use super::Interface;
use super::rewind::{self, Picking};
use crate::render;

/// A question the interface asks before doing something that changes files.
pub enum Confirm {
    Undo(usize),
    /// What a rewind to an earlier prompt brings back, picked from a list.
    Rewind(Picking),
    /// Ctrl+X on a conversation in the `/resume` list.
    Delete(wick_agent::session::Saved),
}

const PROMPT_WIDTH: usize = 60;

/// The turns the last `/undo` took: the messages, and what the checkpoints need to put the
/// files back.
pub struct Redo {
    undone: wick_tools::Undone,
    messages: Vec<wick_wire::Message>,
    keep: usize,
}

/// `/undo` alone opens the rewind list; `/undo N` asks to take back the last N turns.
pub fn propose(interface: &mut Interface, turns: Option<&str>) {
    let Some(turns) = turns else {
        rewind::open_list(interface);
        return;
    };
    let turns = turns.parse().unwrap_or(1);
    if describe(interface, turns, "undo").is_some() {
        interface.confirm = Some(Confirm::Undo(turns));
    }
}

/// Says what going back `turns` turns would do: the prompt, and the files it would restore.
/// Returns whether the files were saved, or nothing when there is no turn to go back to.
pub fn describe(interface: &mut Interface, turns: usize, verb: &str) -> Option<bool> {
    let session = interface.session.as_mut()?;
    let Some(plan) = session.checkpoints.plan(turns) else {
        interface.say(&format!("nothing to {verb} in this conversation"));
        return None;
    };
    let too_big = !plan.saved && session.checkpoints.is_too_big();
    let large = session.checkpoints.large_files();
    let prompt = interface.prompt_at(plan.keep).unwrap_or_default();
    let what = if plan.turns == 1 {
        "the turn".to_owned()
    } else {
        format!("{} turns, back to", plan.turns)
    };
    interface.say(&format!(
        "{verb} {what} “{}”",
        crate::text::first_line(&prompt, PROMPT_WIDTH)
    ));
    if too_big {
        interface.say("this folder has over 100000 files, so files were not saved; only the conversation goes back");
    } else if !plan.saved {
        interface.say("no files changed; only the conversation goes back");
    }
    if large > 0 {
        interface.say(&format!(
            "{} over 5 MB not saved, left as they are",
            files(large)
        ));
    }
    for (status, path) in &plan.files {
        let what = match status {
            'A' => "delete, it was created",
            'D' => "bring back, it was deleted",
            _ => "restore",
        };
        interface.say(&format!("  {path}  {what}"));
    }
    Some(plan.saved && !plan.files.is_empty())
}

/// The question `/undo` from the phone asks: the turn's prompt and the files that go back.
pub fn phone_question(interface: &Interface) -> Option<String> {
    let plan = interface.session.as_ref()?.checkpoints.plan(1)?;
    let prompt = interface.prompt_at(plan.keep).unwrap_or_default();
    let mut lines = vec![format!(
        "take back the turn “{}”?",
        crate::text::first_line(&prompt, PROMPT_WIDTH)
    )];
    lines.extend(plan.files.iter().map(|(_, path)| format!("  {path}")));
    Some(lines.join("\n"))
}

/// Answers `/undo` from the phone: `true` does it.
pub fn confirm(interface: &mut Interface, accepted: bool) {
    if let Some(Confirm::Undo(turns)) = interface.confirm.take() {
        if accepted {
            take_back(interface, turns);
        } else {
            interface.say("left as it was");
        }
    }
}

/// Keys while a question waits; false when there is none.
pub fn answer(interface: &mut Interface, key: &KeyEvent) -> bool {
    let Some(confirm) = interface.confirm.take() else {
        return false;
    };
    let accepted = matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter);
    match confirm {
        Confirm::Undo(turns) if accepted => take_back(interface, turns),
        Confirm::Undo(_) => interface.say("left as it was"),
        Confirm::Delete(saved) => super::sessions::delete(interface, &saved, accepted),
        Confirm::Rewind(picking) => rewind::answer(interface, picking, key),
    }
    true
}

/// The question under the conversation while one waits.
pub fn question_lines(interface: &Interface) -> Option<Vec<String>> {
    let painter = interface.painter;
    let question = match interface.confirm.as_ref()? {
        Confirm::Undo(_) => "undo this?",
        Confirm::Delete(_) => "delete this conversation?",
        Confirm::Rewind(picking) => return Some(rewind::lines(painter, picking)),
    };
    Some(vec![render::question_line(
        painter,
        question,
        "y yes · any other key no",
    )])
}

/// Takes back the last `turns` turns: the files, and the conversation with the prompt put back
/// in the input.
pub fn take_back(interface: &mut Interface, turns: usize) {
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some((plan, undone)) = session.checkpoints.undo_keeping(turns) else {
        interface.say("nothing to undo");
        return;
    };
    let messages = session.agent.history.get(plan.keep..).unwrap_or_default();
    session.redo = Some(Redo {
        undone,
        messages: messages.to_vec(),
        keep: plan.keep,
    });
    rewind_conversation(interface, plan.keep);
    interface.say(&format!(
        "undone · {} restored · /redo puts it back",
        files(plan.files.len())
    ));
    interface.finished.push(String::new());
}

/// `/redo`: puts back the turns the last `/undo` took, files and messages, when neither the
/// conversation nor the files changed since.
pub fn redo(interface: &mut Interface) {
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some(redo) = session.redo.take() else {
        interface.say("nothing to redo; /redo puts back what /undo took");
        return;
    };
    if session.agent.history.len() != redo.keep {
        interface.say("the conversation went on since /undo, so there is nothing to redo");
        return;
    }
    let restored = match session.checkpoints.redo(&redo.undone) {
        Ok(restored) => restored,
        Err(reason) => {
            session.redo = Some(redo);
            interface.say(&format!("cannot redo: {reason}; undo those changes first"));
            return;
        }
    };
    if let Some(log) = session.agent.session.as_mut() {
        for message in &redo.messages {
            let _ = log.message(message, None, None);
        }
    }
    session.agent.history.extend(redo.messages);
    session.save_checkpoints();
    if interface.hints.undone_prompt {
        interface.editor.clear();
        interface.hints.undone_prompt = false;
    }
    interface.say(&format!("redone · {} back", files(restored.len())));
    interface.finished.push(String::new());
}

/// Cuts the conversation back to its first `keep` messages and puts the prompt that followed
/// them back in the input.
pub fn rewind_conversation(interface: &mut Interface, keep: usize) {
    let prompt = interface.prompt_at(keep);
    if let Some(session) = interface.session.as_mut() {
        session.agent.history.truncate(keep);
        if let Some(log) = session.agent.session.as_mut() {
            let _ = log.rewind(keep);
        }
        session.save_checkpoints();
    }
    if let Some(prompt) = prompt {
        interface.editor.clear();
        interface.editor.insert(&prompt);
        interface.hints.undone_prompt = true;
    }
}

pub fn files(count: usize) -> String {
    if count == 1 {
        "1 file".to_owned()
    } else {
        format!("{count} files")
    }
}
