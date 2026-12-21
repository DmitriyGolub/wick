//! The list that opens above the input while a `/` command is typed: every command and skill
//! that matches the typed text, best first, ↑ ↓ to pick, Tab to complete, Enter to run, Esc to
//! close. An `@` word opens the same list with project files; Tab or Enter puts the path in, or
//! attaches the picture when the file is one.
//! After `/model ` or `/resume ` it lists what the command takes, narrowed by the typed text.

use crossterm::event::{KeyCode, KeyEvent};
use wick_tools::{Skill, SkillKind};

use super::Interface;
use crate::text::first_line;

const SHOWN: usize = 8;
const MODES: &[(&str, &str)] = &[
    ("ask", "asks before edits and commands"),
    ("auto-edit", "edits without asking, asks before commands"),
    ("plan", "reads and plans, changes nothing"),
    ("yolo", "asks nothing"),
];
const EFFORTS: &[(&str, &str)] = &[
    ("low", "think briefly"),
    ("medium", "think more"),
    ("high", "think the most"),
    ("off", "no thinking"),
    ("default", "what the model does by itself"),
];
const HINT_WIDTH: usize = 60;
/// Files read for `@` mentions, so a huge tree does not stall the input.
const MENTION_FILES: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    pub hint: String,
}

impl Choice {
    pub fn new(name: impl Into<String>, hint: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            hint: hint.into(),
        }
    }

    /// A row that only says something, such as why the list is empty; Enter takes nothing.
    pub fn note(hint: impl Into<String>) -> Self {
        Self::new(String::new(), hint)
    }
}

impl Interface {
    /// Opens the list of what `command` takes, on its first row.
    pub(super) fn open_choices(&mut self, command: &'static str, choices: Vec<Choice>) {
        self.open_searched(command, choices, Vec::new());
    }

    /// Opens the list of what `command` takes, each row also found by its text in `searched`.
    pub(super) fn open_searched(
        &mut self,
        command: &'static str,
        choices: Vec<Choice>,
        searched: Vec<String>,
    ) {
        self.completion.index = 0;
        self.completion.arguments = Some(super::state::Arguments {
            command,
            choices,
            searched,
        });
    }

    /// Puts `typed` back in the input with its list open on `index`, so the next Enter goes on.
    pub(super) fn reopen_list(&mut self, typed: &str, opener: fn(&mut Interface), index: usize) {
        self.editor.clear();
        self.editor.insert(typed);
        self.completion.closed_at = None;
        opener(self);
        self.completion.reopened_at = Some(index);
    }

    /// What the list shows now: empty unless the input is one `/word` and the list is open.
    pub(super) fn choices(&self) -> Vec<Choice> {
        let typed = self.editor.text();
        if self.completion.closed_at.as_deref() == Some(typed.as_str()) {
            return Vec::new();
        }
        if let Some(query) = self.editor.word_before_cursor().strip_prefix('@') {
            return mentions(&self.completion.files, query);
        }
        if let Some((arguments, query)) = self.arguments_typed() {
            return matching_arguments(&arguments.choices, &arguments.searched, &query);
        }
        if !typed.starts_with('/')
            || typed.contains(char::is_whitespace)
            || self.completion.closed_at.as_deref() == Some(typed.as_str())
        {
            return Vec::new();
        }
        let commands = super::commands::COMMANDS.iter().map(|command| {
            let hint = if command.aliases.is_empty() {
                command.help.to_owned()
            } else {
                format!("{} · also {}", command.help, command.aliases.join(" "))
            };
            (
                Choice {
                    name: command.name.to_owned(),
                    hint,
                },
                command.aliases,
            )
        });
        let skills = self.invocable_skills().map(|skill| {
            let choice = Choice {
                name: format!("/{}", skill.name),
                hint: skill_hint(skill),
            };
            (choice, &[] as &[&str])
        });
        let mut seen = Vec::new();
        let mut found: Vec<(u8, Choice)> = commands
            .chain(skills)
            .filter_map(|(choice, aliases)| {
                Some((command_rank(&typed, &choice.name, aliases)?, choice))
            })
            .filter(|(_, choice)| {
                let new = !seen.contains(&choice.name);
                seen.push(choice.name.clone());
                new
            })
            .collect();
        found.sort_by_key(|(rank, choice)| (choice.name != typed, *rank));
        found.into_iter().map(|(_, choice)| choice).collect()
    }

    fn invocable_skills(&self) -> impl Iterator<Item = &Skill> {
        self.services
            .skills
            .list
            .iter()
            .filter(|skill| skill.user_invocable)
    }

    /// What `/name` that is neither a command nor a skill gets: the closest name, if one is near.
    /// `/name` runs a command or a skill.
    pub(super) fn runs_command(&self, name: &str) -> bool {
        super::commands::find(name).is_some()
            || self
                .invocable_skills()
                .any(|skill| name.strip_prefix('/') == Some(skill.name.as_str()))
    }

    pub(super) fn unknown_command(&self, name: &str) -> String {
        let commands = super::commands::COMMANDS
            .iter()
            .flat_map(|command| {
                std::iter::once(command.name).chain(command.aliases.iter().copied())
            })
            .map(str::to_owned);
        let skills = self
            .invocable_skills()
            .map(|skill| format!("/{}", skill.name));
        let known: Vec<String> = commands.chain(skills).collect();
        match closest(name, &known) {
            Some(near) => format!("unknown command {name} · did you mean {near}?"),
            None => format!("unknown command {name}; / lists them"),
        }
    }

    /// Keys while the list is open; false when the key is not for the list.
    pub(super) fn complete(&mut self, key: &KeyEvent) -> bool {
        let choices = self.choices();
        if choices.is_empty() {
            return false;
        }
        let selected = self.completion.index.min(choices.len() - 1);
        if let Some((arguments, _)) = self.arguments_typed() {
            let command = arguments.command;
            return self.complete_argument(key, command, &choices, selected);
        }
        match key.code {
            KeyCode::Up => {
                self.completion.index = selected.checked_sub(1).unwrap_or(choices.len() - 1);
            }
            KeyCode::Down => self.completion.index = (selected + 1) % choices.len(),
            KeyCode::Tab | KeyCode::Enter if choices[selected].name.starts_with('@') => {
                let name = &choices[selected].name;
                let picture = self.image_label(&self.root.join(&name[1..]));
                let path = picture.unwrap_or_else(|| name.clone()) + " ";
                self.editor.replace_word_before_cursor(&path);
                self.completion.index = 0;
            }
            KeyCode::Tab => self.take_choice(&choices[selected].name, " "),
            KeyCode::Enter => {
                if let Some(name) = taken_on_enter(&self.editor.text(), &choices, selected) {
                    self.take_choice(&name, "");
                }
                self.submit();
            }
            KeyCode::Esc if is_command_word(&self.editor.text()) => self.editor.clear(),
            KeyCode::Esc => self.completion.closed_at = Some(self.editor.text()),
            _ => return false,
        }
        true
    }

    /// Reads the project's files when an `@` word starts, for the list to match against.
    pub(super) fn refresh_mentions(&mut self) {
        let word = self.editor.word_before_cursor();
        if word == "@" || (word.starts_with('@') && self.completion.files.is_empty()) {
            self.completion.files = wick_tools::project_files(&self.root, MENTION_FILES);
        }
    }

    /// The argument list of the command typed so far, and the text after the command.
    fn arguments_typed(&self) -> Option<(&super::state::Arguments, String)> {
        let typed = self.editor.text();
        let (command, query) = typed.split_once(' ')?;
        let arguments = self.completion.arguments.as_ref()?;
        (arguments.command == command).then(|| (arguments, query.to_owned()))
    }

    /// Opens the argument list when `/model ` or `/resume ` has just been typed.
    pub(super) fn refresh_arguments(&mut self) {
        let typed = self.editor.text();
        let Some((command, _)) = typed.split_once(' ') else {
            return;
        };
        let open = self
            .completion
            .arguments
            .as_ref()
            .is_some_and(|arguments| arguments.command == command);
        if !open {
            match command {
                "/model" => super::models::open_list(self),
                "/resume" => super::sessions::open_list(self),
                super::rewind::COMMAND => super::rewind::open_list(self),
                "/mode" => self.open_fixed("/mode", MODES),
                "/effort" => self.open_fixed("/effort", EFFORTS),
                "/statusline" => super::statusline::open_list(self),
                "/config" => super::settings::open_list(self),
                "/theme" => super::settings::open_theme_list(self),
                "/jobs" => super::jobs_view::open_list(self),
                "/mcp" => super::mcp_view::open_list(self),
                "/memory" => super::memory::open_list(self),
                "/login" => super::onboarding::open_list(self),
                "/logout" => super::onboarding::open_logout_list(self),
                "/workflows" => super::workflows::open_list(self),
                super::open::COMMAND => super::open::open_list(self),
                "/output-style" => self.open_fixed("/output-style", &super::style::choices()),
                _ => {}
            }
        }
    }

    fn open_fixed(&mut self, command: &'static str, values: &[(&str, &str)]) {
        let choices = values
            .iter()
            .map(|(name, hint)| Choice::new(*name, *hint))
            .collect();
        self.open_choices(command, choices);
    }

    fn complete_argument(
        &mut self,
        key: &KeyEvent,
        command: &str,
        choices: &[Choice],
        selected: usize,
    ) -> bool {
        let picked = &choices[selected].name;
        match key.code {
            KeyCode::Up => {
                self.completion.index = selected.checked_sub(1).unwrap_or(choices.len() - 1);
            }
            KeyCode::Down => self.completion.index = (selected + 1) % choices.len(),
            KeyCode::Tab if !picked.is_empty() => {
                self.take_choice(&format!("{command} {picked}"), "");
            }
            KeyCode::Char('x') if command == "/jobs" && self.editor.text() == "/jobs " => {
                if !picked.is_empty() {
                    super::jobs_view::ask_stop(self, picked);
                }
            }
            KeyCode::Enter if !picked.is_empty() => {
                self.take_choice(&format!("{command} {picked}"), "");
                self.submit();
            }
            KeyCode::Esc => self.close_arguments(),
            KeyCode::Char('x')
                if command == "/resume"
                    && !picked.is_empty()
                    && key
                        .modifiers
                        .contains(crossterm::event::KeyModifiers::CONTROL) =>
            {
                super::sessions::propose_delete(self, &picked.clone());
            }
            KeyCode::Tab | KeyCode::Enter => {}
            _ => return false,
        }
        true
    }

    /// Esc on a command's list: the list closes and the command leaves the input with it.
    fn close_arguments(&mut self) {
        self.editor.clear();
        self.completion.arguments = None;
        self.completion.index = 0;
        self.completion.closed_at = None;
    }

    fn take_choice(&mut self, name: &str, after: &str) {
        self.editor.clear();
        self.editor.insert(&format!("{name}{after}"));
        self.completion.index = 0;
    }
}

/// The picked choice Enter runs instead of the typed text: only when the text is not a whole
/// command of its own, so `/mode` never runs `/model`.
fn taken_on_enter(typed: &str, choices: &[Choice], selected: usize) -> Option<String> {
    let whole =
        choices.iter().any(|choice| choice.name == typed) || super::commands::find(typed).is_some();
    let picked = choices.get(selected)?;
    (!whole).then(|| picked.name.clone())
}

/// How well `typed` matches a command: 0 its name starts so, 1 an alias does, 2 the name holds
/// it, 3 the name holds its letters in order; none when it does not match.
fn command_rank(typed: &str, name: &str, aliases: &[&str]) -> Option<u8> {
    let typed = typed.to_lowercase();
    let name = name.to_lowercase();
    let letters = typed.trim_start_matches('/');
    if name.starts_with(&typed) {
        Some(0)
    } else if aliases.iter().any(|alias| alias.starts_with(&typed)) {
        Some(1)
    } else if name.contains(letters) {
        Some(2)
    } else {
        let mut rest = name.chars();
        letters
            .chars()
            .all(|letter| rest.any(|character| character == letter))
            .then_some(3)
    }
}

/// The known name nearest to `name`: at most two edits away, or sharing its first three letters.
fn closest<'known>(name: &str, known: &'known [String]) -> Option<&'known str> {
    let letters: Vec<char> = name.trim_start_matches('/').chars().collect();
    known
        .iter()
        .filter_map(|candidate| {
            let other: Vec<char> = candidate.trim_start_matches('/').chars().collect();
            let distance = edit_distance(&letters, &other);
            let shared = letters
                .iter()
                .zip(&other)
                .take_while(|(left, right)| left == right)
                .count();
            (distance <= 2 || shared >= 3).then_some((distance, candidate.as_str()))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, candidate)| candidate)
}

/// Levenshtein distance: the fewest inserts, deletes and swaps of one letter between the two.
fn edit_distance(left: &[char], right: &[char]) -> usize {
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (row, left_character) in left.iter().enumerate() {
        let mut current = vec![row + 1];
        for (column, right_character) in right.iter().enumerate() {
            let swap = previous[column] + usize::from(left_character != right_character);
            current.push(swap.min(previous[column + 1] + 1).min(current[column] + 1));
        }
        previous = current;
    }
    previous[right.len()]
}

/// The values whose name, note or searched text holds every typed word; a blank name means
/// still asking.
fn matching_arguments(choices: &[Choice], searched: &[String], query: &str) -> Vec<Choice> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    choices
        .iter()
        .enumerate()
        .filter(|(index, choice)| {
            let more = searched.get(*index).map_or("", String::as_str);
            let text = format!("{} {} {more}", choice.name, choice.hint).to_lowercase();
            choice.name.is_empty() || words.iter().all(|word| text.contains(word.as_str()))
        })
        .map(|(_, choice)| choice.clone())
        .collect()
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
        Some(hint) => format!(
            "{kind} {hint} · {}",
            first_line(&skill.description, HINT_WIDTH)
        ),
        None => format!("{kind} · {}", first_line(&skill.description, HINT_WIDTH)),
    }
}

/// A `/` and the start of a command's name, nothing after it: Esc on its list takes it away.
fn is_command_word(typed: &str) -> bool {
    typed.starts_with('/') && !typed.contains(char::is_whitespace)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use wick_tools::Scope;

    use super::*;

    #[test]
    fn esc_takes_a_half_typed_command_away_but_keeps_other_text() {
        assert!(super::is_command_word("/stat"));
        assert!(!super::is_command_word("/model qwen"));
        assert!(!super::is_command_word("look at @src"));
    }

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
            .map(|name| Choice::new(name, String::new()))
            .to_vec();
        assert_eq!(taken_on_enter("/mode", &choices, 0), None);
        assert_eq!(
            taken_on_enter("/mo", &choices, 0).as_deref(),
            Some("/model")
        );
        assert_eq!(taken_on_enter("/mo", &choices, 1).as_deref(), Some("/mode"));
        assert_eq!(taken_on_enter("/md", &choices, 1).as_deref(), Some("/mode"));
        let quit = [Choice::new("/quit", String::new())];
        assert_eq!(taken_on_enter("/exit", &quit, 0), None);
    }

    #[test]
    fn commands_match_by_prefix_then_alias_then_substring_then_letters() {
        assert_eq!(command_rank("/sta", "/status", &[]), Some(0));
        assert_eq!(command_rank("/ex", "/quit", &["/exit", "/q"]), Some(1));
        assert_eq!(command_rank("/line", "/statusline", &[]), Some(2));
        assert_eq!(command_rank("/stl", "/statusline", &[]), Some(3));
        assert_eq!(command_rank("/xyz", "/status", &[]), None);
        assert_eq!(command_rank("/", "/help", &[]), Some(0));
    }

    #[test]
    fn unknown_commands_suggest_the_closest_name() {
        let known: Vec<String> = ["/status", "/statusline", "/resume", "/quit"]
            .map(str::to_owned)
            .to_vec();
        assert_eq!(closest("/statx", &known), Some("/status"));
        assert_eq!(closest("/resme", &known), Some("/resume"));
        assert_eq!(closest("/statuslines", &known), Some("/statusline"));
        assert_eq!(closest("/zzzzzz", &known), None);
        assert_eq!(edit_distance(&['a', 'b'], &['b', 'a']), 2);
    }

    #[test]
    fn arguments_are_found_by_their_searched_text_too() {
        let choices: Vec<Choice> = ["1", "2"]
            .map(|name| Choice {
                name: name.into(),
                hint: format!("conversation {name}"),
            })
            .to_vec();
        let searched = vec!["fix auth\nadd a zebra test".to_owned(), "docs".to_owned()];
        let names = |query: &str| -> Vec<String> {
            matching_arguments(&choices, &searched, query)
                .into_iter()
                .map(|choice| choice.name)
                .collect()
        };
        assert_eq!(names("Zebra"), ["1"]);
        assert_eq!(names("conversation 2"), ["2"]);
        assert_eq!(names("nothing"), Vec::<String>::new());
        assert_eq!(matching_arguments(&choices, &[], "docs"), []);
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
