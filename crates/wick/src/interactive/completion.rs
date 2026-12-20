//! The list that opens above the input while a `/` command is typed: commands and skills whose
//! names start with the typed text, ↑ ↓ to pick, Tab to complete, Enter to run, Esc to close.
//! An `@` word opens the same list with project files; Tab or Enter puts the path in.

use crossterm::event::{KeyCode, KeyEvent};
use wick_tools::{Skill, SkillKind};

use super::Interface;

/// The `/` commands with their arguments and what they do; `/help` prints the same list.
pub const COMMANDS: &[(&str, &str)] = &[
    ("/new", "start a new conversation"),
    ("/clear", "the same as /new"),
    (
        "/resume [N]",
        "list earlier conversations here, or continue number N",
    ),
    (
        "/undo [N]",
        "take back the last turn, or N turns: messages and file changes",
    ),
    (
        "/compact",
        "fold older turns: keep the words, drop tool output",
    ),
    (
        "/compact summary",
        "let the model summarize the conversation instead",
    ),
    (
        "/model [TEXT]",
        "list the models, or switch to a number, a name or the one TEXT matches",
    ),
    ("/plan", "plan without changing anything; again to go back"),
    (
        "/mode [MODE]",
        "show the mode, or switch to ask, auto-edit, plan or yolo",
    ),
    (
        "/init",
        "let the model study the project and write or update AGENTS.md",
    ),
    (
        "/diff [N]",
        "the files this conversation changed, or git's changes; N is a page",
    ),
    (
        "/review [BRANCH]",
        "review uncommitted changes, or the branch against BRANCH, read-only",
    ),
    (
        "/effort [LEVEL]",
        "how hard the model thinks: low, medium, high, off or default",
    ),
    (
        "/status",
        "model, provider, context, cost, cache, sandbox, MCP and the session",
    ),
    ("/copy", "copy the last answer to the clipboard"),
    (
        "/export [FILE]",
        "save the conversation as Markdown, wick-ID.md by default",
    ),
    ("/rename NAME", "name this conversation in /resume"),
    (
        "/skills",
        "the skills and commands found here and in your home folder",
    ),
    (
        "/remote [off]",
        "drive this session from Telegram; off stops it",
    ),
    ("/help", "keys and commands"),
    ("/quit", "leave (Ctrl+D also works)"),
];
const SHOWN: usize = 8;
/// Files read for `@` mentions, so a huge tree does not stall the input.
const MENTION_FILES: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    pub hint: String,
}

impl Interface {
    /// What the list shows now: empty unless the input is one `/word` and the list is open.
    pub(super) fn choices(&self) -> Vec<Choice> {
        let typed = self.editor.text();
        if self.completion_closed_at.as_deref() == Some(typed.as_str()) {
            return Vec::new();
        }
        if let Some(query) = self.editor.word_before_cursor().strip_prefix('@') {
            return mentions(&self.mention_files, query);
        }
        if !typed.starts_with('/')
            || typed.contains(char::is_whitespace)
            || self.completion_closed_at.as_deref() == Some(typed.as_str())
        {
            return Vec::new();
        }
        let commands = COMMANDS.iter().map(|(usage, hint)| Choice {
            name: usage.split(' ').next().unwrap_or(usage).to_owned(),
            hint: (*hint).to_owned(),
        });
        let skills = self
            .skills
            .list
            .iter()
            .filter(|skill| skill.user_invocable)
            .map(|skill| Choice {
                name: format!("/{}", skill.name),
                hint: skill_hint(skill),
            });
        let mut seen = Vec::new();
        let mut found: Vec<Choice> = commands
            .chain(skills)
            .filter(|choice| choice.name.starts_with(&typed))
            .filter(|choice| {
                let new = !seen.contains(&choice.name);
                seen.push(choice.name.clone());
                new
            })
            .take(SHOWN)
            .collect();
        found.sort_by_key(|choice| choice.name != typed);
        found
    }

    /// Keys while the list is open; false when the key is not for the list.
    pub(super) fn complete(&mut self, key: &KeyEvent) -> bool {
        let choices = self.choices();
        if choices.is_empty() {
            return false;
        }
        let selected = self.completion_index.min(choices.len() - 1);
        match key.code {
            KeyCode::Up => {
                self.completion_index = selected.checked_sub(1).unwrap_or(choices.len() - 1);
            }
            KeyCode::Down => self.completion_index = (selected + 1) % choices.len(),
            KeyCode::Tab | KeyCode::Enter if choices[selected].name.starts_with('@') => {
                let path = format!("{} ", choices[selected].name);
                self.editor.replace_word_before_cursor(&path);
                self.completion_index = 0;
            }
            KeyCode::Tab => self.take_choice(&choices[selected].name, " "),
            KeyCode::Enter => {
                if let Some(name) = taken_on_enter(&self.editor.text(), &choices, selected) {
                    self.take_choice(&name, "");
                }
                self.submit();
            }
            KeyCode::Esc => self.completion_closed_at = Some(self.editor.text()),
            _ => return false,
        }
        true
    }

    /// Reads the project's files when an `@` word starts, for the list to match against.
    pub(super) fn refresh_mentions(&mut self) {
        let word = self.editor.word_before_cursor();
        if word == "@" || (word.starts_with('@') && self.mention_files.is_empty()) {
            let root = self
                .session
                .as_ref()
                .map(|session| session.agent.root.clone())
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_default();
            self.mention_files = wick_tools::project_files(&root, MENTION_FILES);
        }
    }

    fn take_choice(&mut self, name: &str, after: &str) {
        self.editor.clear();
        self.editor.insert(&format!("{name}{after}"));
        self.completion_index = 0;
    }
}

/// The picked choice Enter runs instead of the typed text: only when the text is the start of it
/// and not a whole command of its own, so `/mode` never runs `/model`.
fn taken_on_enter(typed: &str, choices: &[Choice], selected: usize) -> Option<String> {
    let whole = choices.iter().any(|choice| choice.name == typed);
    let picked = choices.get(selected)?;
    (!whole && picked.name.starts_with(typed)).then(|| picked.name.clone())
}

/// Paths that start with `query` first, then those whose file name does, then any that
/// contain it; shorter paths first within each.
fn mentions(files: &[String], query: &str) -> Vec<Choice> {
    let query = query.to_lowercase();
    let mut found: Vec<(usize, &String)> = files
        .iter()
        .filter_map(|path| {
            let lower = path.to_lowercase();
            let name = lower.rsplit('/').next().unwrap_or_default();
            let rank = if lower.starts_with(&query) {
                0
            } else if name.starts_with(&query) {
                1
            } else if lower.contains(&query) {
                2
            } else {
                return None;
            };
            Some((rank, path))
        })
        .collect();
    found.sort_by_key(|(rank, path)| (*rank, path.len()));
    found
        .into_iter()
        .take(SHOWN)
        .map(|(_, path)| Choice {
            name: format!("@{path}"),
            hint: String::new(),
        })
        .collect()
}

fn skill_hint(skill: &Skill) -> String {
    let kind = match skill.kind {
        SkillKind::Skill => "skill",
        SkillKind::Command => "command",
    };
    match &skill.argument_hint {
        Some(hint) => format!("{kind} {hint} · {}", first_line(&skill.description)),
        None => format!("{kind} · {}", first_line(&skill.description)),
    }
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() > 60 {
        line.chars().take(59).collect::<String>() + "…"
    } else {
        line.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use wick_tools::Scope;

    use super::*;

    #[test]
    fn mentions_rank_path_prefix_then_name_then_substring() {
        let files: Vec<String> = ["docs/main.md", "src/main.rs", "main.rs", "src/domain.rs"]
            .map(str::to_owned)
            .to_vec();
        let names: Vec<String> = mentions(&files, "Main")
            .into_iter()
            .map(|choice| choice.name)
            .collect();
        assert_eq!(
            names,
            [
                "@main.rs",
                "@src/main.rs",
                "@docs/main.md",
                "@src/domain.rs"
            ]
        );
        assert_eq!(mentions(&files, "zzz").len(), 0);
    }

    #[test]
    fn enter_runs_a_whole_command_as_typed() {
        let choices: Vec<Choice> = ["/model", "/mode"]
            .map(|name| Choice {
                name: name.into(),
                hint: String::new(),
            })
            .to_vec();
        assert_eq!(taken_on_enter("/mode", &choices, 0), None);
        assert_eq!(
            taken_on_enter("/mo", &choices, 0).as_deref(),
            Some("/model")
        );
        assert_eq!(taken_on_enter("/mo", &choices, 1).as_deref(), Some("/mode"));
    }

    #[test]
    fn commands_show_their_argument_hint() {
        let mut command = Skill {
            name: "git:push".into(),
            description: "Push the branch\nand more".into(),
            location: PathBuf::from("/p/.claude/commands/git/push.md"),
            scope: Scope::Project,
            kind: SkillKind::Command,
            model_invocable: false,
            user_invocable: true,
            allowed_tools: Vec::new(),
            argument_hint: Some("[remote]".into()),
        };
        assert_eq!(skill_hint(&command), "command [remote] · Push the branch");
        command.kind = SkillKind::Skill;
        command.argument_hint = None;
        assert_eq!(skill_hint(&command), "skill · Push the branch");
    }
}
