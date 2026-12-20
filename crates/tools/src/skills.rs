//! Agent Skills (agentskills.io): folders with a `SKILL.md`. Only names and descriptions go into
//! the system prompt; the body is loaded by the `skill` tool or by the user's `/name`.

mod allowed;
mod arguments;
mod commands;
mod frontmatter;

use std::collections::HashSet;
use std::fmt::Write;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use wick_wire::ToolSpec;

use crate::{ToolContext, ToolOutput};

/// Each description in the prompt is cut to one line of this many characters.
const DESCRIPTION_CHARS: usize = 160;
/// The whole list in the prompt stays under this size; the tool still knows every name.
const CATALOG_CHARS: usize = 4 * 1024;
const LISTED_FILES: usize = 50;
const FILE_DEPTH: usize = 3;
const MAX_NAME_CHARS: usize = 64;

/// Where a skill folder was found; project skills win over user skills of the same name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Project,
    User,
}

/// A folder with a `SKILL.md`, or a single Markdown file of a custom slash command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Skill,
    Command,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// The `SKILL.md` file.
    pub location: PathBuf,
    pub scope: Scope,
    pub kind: Kind,
    /// `disable-model-invocation: true` keeps the skill out of the prompt and the tool.
    pub model_invocable: bool,
    /// `user-invocable: false` hides the skill from `/name`.
    pub user_invocable: bool,
    /// `allowed-tools` as wick permission rules, allowed without a question while it is active.
    pub allowed_tools: Vec<String>,
    /// `argument-hint`, shown next to `/name` in the list of commands.
    pub argument_hint: Option<String>,
}

impl Skill {
    pub fn folder(&self) -> &Path {
        self.location.parent().unwrap_or(&self.location)
    }
}

/// Every skill found at the start of the session, sorted by name, and what was wrong on the way.
#[derive(Debug, Clone, Default)]
pub struct Skills {
    pub list: Vec<Skill>,
    pub warnings: Vec<String>,
}

impl Skills {
    /// Looks in `folders` in order; the first skill with a name wins, later ones are reported.
    pub fn discover(folders: &[(PathBuf, Scope)]) -> Self {
        let mut skills = Self::default();
        let mut seen_files = HashSet::new();
        for (folder, scope) in folders {
            for location in skill_files(folder) {
                let real = location.canonicalize().unwrap_or_else(|_| location.clone());
                if seen_files.insert(real) {
                    skills.add(&location, *scope);
                }
            }
        }
        skills
            .list
            .sort_by(|left, right| left.name.cmp(&right.name));
        skills
    }

    fn add(&mut self, location: &Path, scope: Scope) {
        match read_skill(location, scope) {
            Ok((skill, warnings)) => {
                self.warnings.extend(warnings);
                if let Some(first) = self.find(&skill.name) {
                    self.warnings.push(format!(
                        "{} is hidden by the skill of the same name in {}",
                        crate::slashed(location),
                        crate::slashed(&first.location)
                    ));
                } else {
                    self.list.push(skill);
                }
            }
            Err(problem) => self
                .warnings
                .push(format!("{} skipped: {problem}", crate::slashed(location))),
        }
    }

    /// The skill a line `/name arguments` starts, if the user may start it.
    pub fn started_by(&self, line: &str) -> Option<&Skill> {
        let command = line.strip_prefix('/')?;
        let name = command.split(char::is_whitespace).next().unwrap_or(command);
        self.find(name).filter(|skill| skill.user_invocable)
    }

    /// Every skill's `allowed-tools`, for the permissions of the session.
    pub fn allowed_tools(&self) -> impl Iterator<Item = (String, Vec<String>)> + '_ {
        self.list
            .iter()
            .filter(|skill| !skill.allowed_tools.is_empty())
            .map(|skill| (skill.name.clone(), skill.allowed_tools.clone()))
    }

    pub fn find(&self, name: &str) -> Option<&Skill> {
        self.list.iter().find(|skill| skill.name == name)
    }

    fn for_model(&self) -> impl Iterator<Item = &Skill> {
        self.list.iter().filter(|skill| skill.model_invocable)
    }

    /// The part of the system prompt that lists the skills; empty when there are none.
    pub fn catalog(&self) -> String {
        let mut lines = Vec::new();
        let mut size = 0;
        let mut left_out = 0;
        for skill in self.for_model() {
            let line = format!("- {}: {}", skill.name, one_line(&skill.description));
            if size + line.len() > CATALOG_CHARS {
                left_out += 1;
                continue;
            }
            size += line.len() + 1;
            lines.push(line);
        }
        if lines.is_empty() && left_out == 0 {
            return String::new();
        }
        let mut text = String::from(
            "Skills: folders of instructions for special tasks. When a task matches a skill's \
             description, call the `skill` tool with its name before you start, and follow what \
             it returns.\n",
        );
        text.push_str(&lines.join("\n"));
        if left_out > 0 {
            let _ = write!(
                text,
                "\n- … {left_out} more; their names are in the `skill` tool"
            );
        }
        text
    }

    /// The `skill` tool, its `name` limited to the skills the model may load; `None` without any.
    pub fn spec(&self) -> Option<ToolSpec> {
        let names: Vec<&str> = self.for_model().map(|skill| skill.name.as_str()).collect();
        if names.is_empty() {
            return None;
        }
        Some(ToolSpec {
            name: "skill".into(),
            description: "Load the instructions of a skill by name. Returns them with the skill's \
                          folder; read the files it mentions from there with `read`."
                .into(),
            parameters: json!({
                "type": "object",
                "properties": {"name": {"type": "string", "enum": names}},
                "required": ["name"],
                "additionalProperties": false,
            }),
        })
    }

    /// For a line `/name arguments` that names a skill the user may start: the note with its
    /// instructions to send before the line, or why it can't be loaded.
    pub fn user_note(&self, line: &str) -> Option<Result<String, String>> {
        let skill = self.started_by(line)?;
        let name = &skill.name;
        let arguments = line
            .split_once(char::is_whitespace)
            .map_or("", |(_, arguments)| arguments);
        Some(activate(skill, arguments.trim()).map(|content| {
            format!("[wick: the user started the skill {name}; follow it]\n{content}\n\n")
        }))
    }
}

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let Some(name) = arguments["name"].as_str() else {
        return ToolOutput::error("name is required");
    };
    let available = || {
        context
            .skills
            .for_model()
            .map(|skill| skill.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    };
    match context.skills.find(name) {
        Some(skill) if skill.model_invocable => match activate(skill, "") {
            Ok(content) => ToolOutput::ok(content),
            Err(problem) => ToolOutput::error(problem),
        },
        Some(_) => ToolOutput::error(format!("only the user can start {name}, by typing /{name}")),
        None => ToolOutput::error(format!("no skill {name}; available: {}", available())),
    }
}

/// The body of the skill with its folder and files, read now so edits since the start count.
fn activate(skill: &Skill, arguments: &str) -> Result<String, String> {
    let text = std::fs::read_to_string(&skill.location)
        .map_err(|error| format!("cannot read {}: {error}", skill.location.display()))?;
    let body = match (frontmatter::parse(&text), skill.kind) {
        (Some(document), _) => document.body,
        (None, Kind::Command) => text.trim().to_owned(),
        (None, Kind::Skill) => {
            return Err(format!("{} lost its header", skill.location.display()));
        }
    };
    let folder = crate::slashed(skill.folder());
    let (mut body, used) =
        arguments::fill(&body.replace("${CLAUDE_SKILL_DIR}", &folder), arguments);
    if !used && !arguments.is_empty() {
        let _ = write!(body, "\n\nARGUMENTS: {arguments}");
    }
    let mut content = format!(
        "<skill_content name=\"{}\">\n{body}\n</skill_content>",
        skill.name
    );
    if skill.kind == Kind::Command {
        return Ok(content);
    }
    let _ = write!(
        content,
        "\n\nSkill folder: {folder}\nRelative paths in this skill are relative to that folder; \
         read them with `read`."
    );
    let files = resources(skill.folder());
    if !files.is_empty() {
        content.push_str("\nFiles in the folder:");
        for file in &files {
            let _ = write!(content, "\n- {file}");
        }
    }
    Ok(content)
}

/// `SKILL.md` files one level below `folder`, in a stable order.
fn skill_files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path().join("SKILL.md"))
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    files
}

fn read_skill(location: &Path, scope: Scope) -> Result<(Skill, Vec<String>), String> {
    let text = std::fs::read_to_string(location).map_err(|error| error.to_string())?;
    let document = frontmatter::parse(&text).ok_or("no `---` header with a description")?;
    let field = |key: &str| {
        document
            .fields
            .get(key)
            .map(|value| value.trim().to_owned())
    };
    let mut description = field("description").unwrap_or_default();
    if description.is_empty() {
        return Err("no description".into());
    }
    if let Some(when) = field("when_to_use").filter(|when| !when.is_empty()) {
        let _ = write!(description, " {when}");
    }
    let folder_name = location
        .parent()
        .and_then(Path::file_name)
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let name = field("name")
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| folder_name.clone());
    let mut warnings = Vec::new();
    if name != folder_name {
        warnings.push(format!(
            "{}: name {name} differs from its folder {folder_name}",
            location.display()
        ));
    }
    if !is_spec_name(&name) {
        warnings.push(format!(
            "{}: name {name} should be up to {MAX_NAME_CHARS} lowercase letters, digits and single hyphens",
            location.display()
        ));
    }
    let skill = Skill {
        name,
        description,
        location: location.to_path_buf(),
        scope,
        kind: Kind::Skill,
        model_invocable: field("disable-model-invocation").as_deref() != Some("true"),
        user_invocable: field("user-invocable").as_deref() != Some("false"),
        allowed_tools: allowed::rules(&field("allowed-tools").unwrap_or_default()),
        argument_hint: field("argument-hint").filter(|hint| !hint.is_empty()),
    };
    Ok((skill, warnings))
}

fn is_spec_name(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && name.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '-'
        })
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
}

fn one_line(text: &str) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= DESCRIPTION_CHARS {
        return joined;
    }
    let cut: String = joined.chars().take(DESCRIPTION_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Files next to `SKILL.md`, relative to the folder, without reading them.
fn resources(folder: &Path) -> Vec<String> {
    let mut files = Vec::new();
    collect(folder, folder, 0, &mut files);
    files.sort();
    if files.len() > LISTED_FILES {
        let more = files.len() - LISTED_FILES;
        files.truncate(LISTED_FILES);
        files.push(format!("… {more} more"));
    }
    files
}

fn collect(base: &Path, folder: &Path, depth: usize, files: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        if hidden || files.len() > LISTED_FILES {
            continue;
        }
        if path.is_dir() {
            if depth < FILE_DEPTH {
                collect(base, &path, depth + 1, files);
            }
        } else if let Ok(relative) = path.strip_prefix(base)
            && relative != Path::new("SKILL.md")
        {
            files.push(relative.to_string_lossy().replace('\\', "/"));
        }
    }
}

#[cfg(test)]
mod tests;
