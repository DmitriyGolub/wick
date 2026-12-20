//! Custom slash commands: Markdown files in `.claude/commands`, `~/.claude/commands` and
//! `~/.codex/prompts`. Each one is a skill the user starts with `/name`; a file in a subfolder
//! is `/folder:name`. The header is optional; only a command with a `description` in it is
//! offered to the model too, as Claude Code does.

use std::path::{Path, PathBuf};

use super::{Kind, Scope, Skill, Skills, allowed, frontmatter};

const FOLDER_DEPTH: usize = 4;
const HINT_CHARS: usize = 80;

impl Skills {
    /// Adds the commands in `folders`; a name already taken by a skill or an earlier command
    /// stays with it.
    pub fn add_commands(&mut self, folders: &[(PathBuf, Scope)]) {
        for (folder, scope) in folders {
            let mut files = Vec::new();
            command_files(folder, 0, &mut files);
            files.sort();
            for file in files {
                self.add_command(folder, &file, *scope);
            }
        }
        self.list.sort_by(|left, right| left.name.cmp(&right.name));
    }

    fn add_command(&mut self, folder: &Path, file: &Path, scope: Scope) {
        let Some(name) = command_name(folder, file) else {
            return;
        };
        let text = match std::fs::read_to_string(file) {
            Ok(text) => text,
            Err(error) => {
                self.warnings
                    .push(format!("{} skipped: {error}", crate::slashed(file)));
                return;
            }
        };
        if let Some(first) = self.find(&name) {
            self.warnings.push(format!(
                "{} is hidden by {}",
                crate::slashed(file),
                crate::slashed(&first.location)
            ));
            return;
        }
        self.list.push(read_command(name, file, scope, &text));
    }
}

fn read_command(name: String, file: &Path, scope: Scope, text: &str) -> Skill {
    let document = frontmatter::parse(text).unwrap_or_else(|| frontmatter::Document {
        body: text.trim().to_owned(),
        ..frontmatter::Document::default()
    });
    let field = |key: &str| {
        document
            .fields
            .get(key)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    let described = field("description");
    Skill {
        name,
        description: described
            .clone()
            .unwrap_or_else(|| first_line(&document.body)),
        location: file.to_path_buf(),
        scope,
        kind: Kind::Command,
        model_invocable: described.is_some()
            && field("disable-model-invocation").as_deref() != Some("true"),
        user_invocable: field("user-invocable").as_deref() != Some("false"),
        allowed_tools: allowed::rules(&field("allowed-tools").unwrap_or_default()),
        argument_hint: field("argument-hint"),
    }
}

/// `review.md` is `review`, `frontend/test.md` is `frontend:test`.
fn command_name(folder: &Path, file: &Path) -> Option<String> {
    let relative = file.strip_prefix(folder).ok()?.with_extension("");
    let parts: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    let name = parts.join(":");
    let valid = !name.is_empty()
        && !name
            .chars()
            .any(|character| character.is_whitespace() || character == '/');
    valid.then_some(name)
}

fn command_files(folder: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() {
            if depth < FOLDER_DEPTH {
                command_files(&path, depth + 1, files);
            }
        } else if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            files.push(path);
        }
    }
}

fn first_line(body: &str) -> String {
    let line = body
        .lines()
        .map(|line| line.trim().trim_start_matches('#').trim())
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    line.chars().take(HINT_CHARS).collect()
}
