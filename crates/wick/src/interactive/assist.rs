//! `/init`: a turn with a ready prompt that writes AGENTS.md.

use std::path::Path;

use super::Interface;

const INIT_PROMPT: &str = include_str!("prompts/init.md");
const NEW_FILE: &str = "AGENTS.md does not exist yet: create it with the write tool.";
const EXISTING_FILE: &str = "AGENTS.md already exists: read it first, keep what is still true, \
fix what is wrong or missing with the edit tool, and do not rewrite it from scratch or drop the \
owner's own rules.";
const OTHER_RULES: &str = "CLAUDE.md exists here too: take what it says into account.";

/// `/init`: the model studies the repository and writes AGENTS.md, or updates the one there.
pub fn init(interface: &mut Interface) {
    let Some(root) = root(interface) else {
        return;
    };
    interface.send("/init", Some(init_prompt(&root)));
}

fn init_prompt(root: &Path) -> String {
    let mut existing = if root.join("AGENTS.md").is_file() {
        EXISTING_FILE.to_owned()
    } else {
        NEW_FILE.to_owned()
    };
    if root.join("CLAUDE.md").is_file() {
        existing.push(' ');
        existing.push_str(OTHER_RULES);
    }
    INIT_PROMPT.trim_end().replace("{existing}", &existing)
}

fn root(interface: &Interface) -> Option<std::path::PathBuf> {
    interface
        .session
        .as_ref()
        .map(|session| session.agent.root.clone())
}

#[cfg(test)]
mod tests;
