//! `/undo`: the turns to take back are shown first, and go back only after a `y`.

use super::Interface;

/// A question the interface asks before doing something that changes files.
pub enum Confirm {
    Undo(usize),
}

const PROMPT_WIDTH: usize = 60;

pub fn propose(interface: &mut Interface, turns: Option<&str>) {
    let turns = turns.and_then(|turns| turns.parse().ok()).unwrap_or(1);
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some(plan) = session.checkpoints.plan(turns) else {
        interface.say("nothing to undo in this conversation");
        return;
    };
    let too_big = !plan.saved && session.checkpoints.is_too_big();
    let prompt = interface.prompt_at(plan.keep).unwrap_or_default();
    let what = if plan.turns == 1 {
        "the turn".to_owned()
    } else {
        format!("{} turns, back to", plan.turns)
    };
    interface.say(&format!(
        "undo {what} “{}”",
        crate::text::first_line(&prompt, PROMPT_WIDTH)
    ));
    if too_big {
        interface.say("this folder has over 100000 files, so files were not saved; only the conversation goes back");
    } else if !plan.saved {
        interface.say("no files changed; only the conversation goes back");
    }
    let large = session_large_files(interface);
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
    interface.confirm = Some(Confirm::Undo(plan.turns));
}

fn session_large_files(interface: &Interface) -> usize {
    interface
        .session
        .as_ref()
        .map_or(0, |session| session.checkpoints.large_files())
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

/// Answers a pending confirmation: `true` does it.
pub fn confirm(interface: &mut Interface, accepted: bool) {
    let Some(Confirm::Undo(turns)) = interface.confirm.take() else {
        return;
    };
    if !accepted {
        interface.say("left as it was");
        return;
    }
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some(plan) = session.checkpoints.undo(turns) else {
        interface.say("nothing to undo");
        return;
    };
    let prompt = interface.prompt_at(plan.keep);
    if let Some(session) = interface.session.as_mut() {
        session.agent.history.truncate(plan.keep);
        if let Some(log) = session.agent.session.as_mut() {
            let _ = log.rewind(plan.keep);
        }
        session.save_checkpoints();
    }
    interface.say(&format!("undone · {} restored", files(plan.files.len())));
    interface.finished.push(String::new());
    if let Some(prompt) = prompt {
        interface.editor.clear();
        interface.editor.insert(&prompt);
        interface.hints.undone_prompt = true;
    }
}

fn files(count: usize) -> String {
    if count == 1 {
        "1 file".to_owned()
    } else {
        format!("{count} files")
    }
}
