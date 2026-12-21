//! `/init` and `/review`: turns with a ready prompt, the first writing AGENTS.md, the second
//! reading the uncommitted changes, or a branch's, without changing anything.

use std::path::Path;

use wick_agent::permissions::Mode;

use super::Interface;
use super::diff::git;

const INIT_PROMPT: &str = include_str!("prompts/init.md");
const REVIEW_PROMPT: &str = include_str!("prompts/review.md");
const SECURITY_PROMPT: &str = include_str!("prompts/security.md");
const NEW_FILE: &str = "AGENTS.md does not exist yet: create it with the write tool.";
const EXISTING_FILE: &str = "AGENTS.md already exists: read it first, keep what is still true, \
fix what is wrong or missing with the edit tool, and do not rewrite it from scratch or drop the \
owner's own rules.";
const OTHER_RULES: &str = "CLAUDE.md exists here too: take what it says into account.";
const UNCOMMITTED: &str = "Review the current uncommitted changes: staged, unstaged and untracked \
files. Start with `git status` and `git diff HEAD`, and read new files whole.";

/// `/init`: the model studies the repository and writes AGENTS.md, or updates the one there.
pub fn init(interface: &mut Interface) {
    let prompt = init_prompt(&interface.root);
    interface.send("/init", Some(prompt));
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

/// `/review [BRANCH]`: a read-only turn that reviews the uncommitted changes, or the changes of
/// this branch against BRANCH.
pub fn review(interface: &mut Interface, branch: Option<&str>) {
    read_only_review(interface, "/review", REVIEW_PROMPT, branch);
}

/// `/security-review [BRANCH]`: the same read-only turn, looking for vulnerabilities only; on a
/// clean tree it compares with the remote's default branch.
pub fn security_review(interface: &mut Interface, branch: Option<&str>) {
    let fallback = default_branch(&interface.root);
    let clean =
        git(&interface.root, &["status", "--porcelain"]).is_some_and(|status| status.is_empty());
    let branch = branch.or(fallback.as_deref().filter(|_| clean));
    read_only_review(interface, "/security-review", SECURITY_PROMPT, branch);
}

/// The branch `origin/HEAD` points at, such as `origin/main`.
fn default_branch(root: &Path) -> Option<String> {
    let reference = git(
        root,
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    )?;
    Some(reference.trim_start_matches("refs/remotes/").to_owned())
}

fn read_only_review(
    interface: &mut Interface,
    command: &str,
    template: &str,
    branch: Option<&str>,
) {
    let target = match review_target(&interface.root, branch) {
        Ok(target) => target,
        Err(problem) => {
            interface.say(&problem);
            return;
        }
    };
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let mode = session.agent.permissions.mode;
    if mode != Mode::Plan {
        session.agent.permissions.mode = Mode::Plan;
        interface.modes.after_review = Some(mode);
    }
    interface.say("reviewing read-only; the mode comes back after the answer");
    let line = branch.map_or_else(|| command.to_owned(), |name| format!("{command} {name}"));
    let prompt = template.trim_end().replace("{target}", &target);
    interface.send(&line, Some(prompt));
}

impl Interface {
    /// After a review turn, the mode the user had before it.
    pub(super) fn end_review(&mut self) {
        let Some(mode) = self.modes.after_review.take() else {
            return;
        };
        if let Some(session) = self.session.as_mut() {
            session.agent.permissions.mode = mode;
        }
    }
}

/// What to review, checked with git first so the model is not sent after nothing.
fn review_target(root: &Path, branch: Option<&str>) -> Result<String, String> {
    if let Some(branch) = branch {
        let base = git(root, &["merge-base", "HEAD", branch])
            .ok_or_else(|| format!("no merge base with {branch}; is it a branch here?"))?;
        return Ok(format!(
            "Review the changes of the current branch against '{branch}'. The merge base is \
             {base}: run `git diff {base}` and `git log --oneline {base}..HEAD` to see them, and \
             note any uncommitted changes on top."
        ));
    }
    let status = git(root, &["status", "--porcelain"])
        .ok_or("this folder is not a git repository; /review reads git changes")?;
    if status.is_empty() {
        return Err("no uncommitted changes; /review BRANCH compares with a branch".into());
    }
    Ok(UNCOMMITTED.into())
}

#[cfg(test)]
mod tests;
