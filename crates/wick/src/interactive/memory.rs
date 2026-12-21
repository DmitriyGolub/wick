//! `/memory`: the rule files in the prompt, and `/memory N` to edit one. A line `# text` adds
//! `- text` to the nearest rule file after a `y`.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use wick_agent::rules::RuleFile;

use super::Interface;
use super::asks::Ask;
use super::completion::Choice;
use super::state::Arguments;
use crate::render::thousands;

const SHOWN_WIDTH: usize = 50;
const RELOADED: &str = "rules reloaded; the next turn sends a new prompt, so the cache starts over";

fn files(interface: &Interface) -> Vec<RuleFile> {
    let config = crate::config::load_or_default();
    let sources = crate::setup::rule_sources(&config, &crate::paths::Paths::detect());
    wick_agent::rules::rule_files(&interface.root, &sources)
}

/// `/memory` lists the files, `/memory N` opens file N in `$EDITOR`.
pub fn command(interface: &mut Interface, wanted: Option<&str>) {
    let files = files(interface);
    let Some(wanted) = wanted else {
        list(interface, &files);
        return;
    };
    let picked = wanted
        .parse::<usize>()
        .ok()
        .and_then(|number| files.get(number.wrapping_sub(1)));
    match picked {
        Some(file) => {
            let path = file.path.clone();
            if super::external::open_file(interface, &path) {
                reload(interface);
            }
        }
        None => interface.say(&format!("no rule file {wanted}; /memory lists them")),
    }
}

/// The list under the input after `/memory `.
pub fn open_list(interface: &mut Interface) {
    let choices = files(interface)
        .iter()
        .enumerate()
        .map(|(index, file)| Choice {
            name: (index + 1).to_string(),
            hint: format!("{} · ~{} tokens", file.shown, tokens(file)),
        })
        .collect();
    interface.completion.index = 0;
    interface.completion.arguments = Some(Arguments {
        command: "/memory",
        choices,
        searched: Vec::new(),
    });
}

fn tokens(file: &RuleFile) -> String {
    thousands(file.characters.div_ceil(4) as u64)
}

fn list(interface: &mut Interface, files: &[RuleFile]) {
    if files.is_empty() {
        interface.say("no rule files; # text starts an AGENTS.md here, /init writes a fuller one");
        return;
    }
    interface.say("rule files in the prompt, outer first; the nearest has the last word");
    for (index, file) in files.iter().enumerate() {
        let mark = if file.imported { "↳ " } else { "" };
        let shown = crate::text::cut_front(&file.shown, SHOWN_WIDTH);
        interface.say(&format!(
            "{:>3}  {mark}{shown}  ~{} tokens",
            index + 1,
            tokens(file)
        ));
    }
    interface.say("/memory N opens one in $EDITOR · # text adds a line to the nearest one");
    interface.finished.push(String::new());
}

/// The text of a `# text` line: one line, a space after the mark.
pub fn note(prompt: &str) -> Option<&str> {
    let text = prompt.strip_prefix("# ")?.trim();
    (!text.is_empty() && !prompt.contains('\n')).then_some(text)
}

/// Asks before adding `text` to the nearest rule file.
pub fn propose(interface: &mut Interface, text: &str) {
    let file = nearest_file(&interface.root);
    interface.hints.asking = Some(Ask::Remember {
        text: text.to_owned(),
        file,
    });
}

/// The rule file of the folder nearest to `root`, else a new `AGENTS.md` in `root`. A folder
/// with only `CLAUDE.md` keeps it, since a new `AGENTS.md` would hide it.
fn nearest_file(root: &Path) -> PathBuf {
    wick_agent::rules::project_files(root)
        .pop()
        .unwrap_or_else(|| root.join("AGENTS.md"))
}

pub fn remember(interface: &mut Interface, text: &str, file: &Path) {
    match append(file, text) {
        Ok(()) => {
            interface.say(&format!("added to {}", super::asks::shown(file)));
            reload(interface);
        }
        Err(error) => interface.say(&format!("cannot write {}: {error}", file.display())),
    }
}

fn append(file: &Path, text: &str) -> std::io::Result<()> {
    let existing = std::fs::read_to_string(file).unwrap_or_default();
    let mut output = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(file)?;
    let separator = if existing.is_empty() || existing.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    writeln!(output, "{separator}- {text}")
}

/// Reads the rule files again into the system prompt.
fn reload(interface: &mut Interface) {
    let config = crate::config::load_or_default();
    let sources = crate::setup::rule_sources(&config, &crate::paths::Paths::detect());
    let rules = wick_agent::rules::rules(&interface.root, &sources);
    let catalog = interface.services.skills.catalog();
    let Some(session) = interface.session.as_mut() else {
        interface.say("the rules reach the model in the next conversation");
        return;
    };
    let updated = wick_agent::environment::with_rules(&session.agent.system, &rules, &catalog);
    if updated != session.agent.system {
        session.agent.system = updated;
        session.agent.cache.expect("the rules changed");
        interface.say(RELOADED);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_one_line_after_a_hash_and_a_space() {
        assert_eq!(note("# always use tabs"), Some("always use tabs"));
        assert_eq!(note("#123 is broken"), None);
        assert_eq!(note("# "), None);
        assert_eq!(note("# title\nbody"), None);
    }

    #[test]
    fn notes_go_to_the_nearest_rule_file_on_a_line_of_their_own() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::create_dir_all(root.join("app")).unwrap();
        assert_eq!(nearest_file(&root.join("app")), root.join("app/AGENTS.md"));
        std::fs::write(root.join("CLAUDE.md"), "# Rules\nbe brief").unwrap();
        let nearest = nearest_file(&root.join("app"));
        assert_eq!(nearest, root.join("CLAUDE.md"));
        append(&nearest, "use tabs").unwrap();
        append(&nearest, "no emoji").unwrap();
        assert_eq!(
            std::fs::read_to_string(&nearest).unwrap(),
            "# Rules\nbe brief\n- use tabs\n- no emoji\n"
        );
    }
}
