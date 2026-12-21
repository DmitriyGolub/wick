//! Workflow files. A workflow is a Markdown file named after it: `# Stage` headings run one
//! after another, the `## Step` headings inside a stage run at the same time, each as a subagent
//! with the step's text as its task. A stage without steps is one step. `$ARGUMENTS` takes the
//! text typed after the name. Claude Code's JavaScript workflows are listed too; the model
//! carries those out with its `agent` tool.

use std::path::{Path, PathBuf};

const PROJECT_FOLDERS: [&str; 2] = [".wick/workflows", ".claude/workflows"];
const ARGUMENTS: &str = "$ARGUMENTS";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workflow {
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    pub body: Body,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Stages(Vec<Stage>),
    /// A Claude Code workflow script, run by the model.
    Script(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    pub title: String,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub name: String,
    pub prompt: String,
}

impl Step {
    /// The task with the typed text in place of `$ARGUMENTS`, or after it when it has none.
    pub fn task(&self, arguments: &str) -> String {
        if self.prompt.contains(ARGUMENTS) {
            self.prompt.replace(ARGUMENTS, arguments)
        } else if arguments.is_empty() {
            self.prompt.clone()
        } else {
            format!("{}\n\nInput: {arguments}", self.prompt)
        }
    }
}

/// Every workflow here, the first of a name winning: the project's when it is trusted, nearest
/// folder first, then the user's. Notes say what was skipped.
pub fn discover(
    root: &Path,
    user_folders: &[PathBuf],
    trusted: bool,
) -> (Vec<Workflow>, Vec<String>) {
    let project = project_folders(root);
    let mut notes = Vec::new();
    let mut folders = user_folders.to_vec();
    let found_in_project = project.iter().any(|folder| folder.is_dir());
    if trusted {
        folders.splice(0..0, project);
    } else if found_in_project {
        notes.push("the project's workflows are skipped: the folder is not trusted".to_owned());
    }
    let mut workflows: Vec<Workflow> = Vec::new();
    for folder in folders {
        for path in files(&folder) {
            match read(&path) {
                Ok(workflow) if workflows.iter().all(|known| known.name != workflow.name) => {
                    workflows.push(workflow);
                }
                Ok(_) => {}
                Err(problem) => notes.push(problem),
            }
        }
    }
    workflows.sort_by(|left, right| left.name.cmp(&right.name));
    (workflows, notes)
}

fn project_folders(root: &Path) -> Vec<PathBuf> {
    let top = root
        .ancestors()
        .find(|folder| folder.join(".git").exists())
        .unwrap_or(root);
    root.ancestors()
        .take_while(|folder| folder.starts_with(top))
        .flat_map(|folder| PROJECT_FOLDERS.map(|inside| folder.join(inside)))
        .collect()
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "md" || extension == "js")
        })
        .collect();
    files.sort();
    files
}

fn read(path: &Path) -> Result<Workflow, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    let stem = path
        .file_stem()
        .map_or_else(String::new, |stem| stem.to_string_lossy().into_owned());
    if path.extension().is_some_and(|extension| extension == "js") {
        return Ok(Workflow {
            name: quoted_value(&text, "name").unwrap_or(stem),
            description: quoted_value(&text, "description").unwrap_or_default(),
            path: path.to_path_buf(),
            body: Body::Script(text),
        });
    }
    let (description, rest) = front_matter(&text);
    let stages = stages(rest);
    if stages.is_empty() {
        return Err(format!(
            "{}: no # stage or ## step headings",
            path.display()
        ));
    }
    Ok(Workflow {
        name: stem,
        description,
        path: path.to_path_buf(),
        body: Body::Stages(stages),
    })
}

/// The `description:` of a `---` block at the top, and the text after the block.
fn front_matter(text: &str) -> (String, &str) {
    let Some(inner) = text.strip_prefix("---\n") else {
        return (String::new(), text);
    };
    let Some((block, rest)) = inner.split_once("\n---") else {
        return (String::new(), text);
    };
    let description = block
        .lines()
        .find_map(|line| line.strip_prefix("description:"))
        .map_or_else(String::new, |value| {
            value.trim().trim_matches(['"', '\'']).to_owned()
        });
    (description, rest.trim_start_matches(['-', '\n']))
}

/// `name: 'value'` in a script's `meta` object.
fn quoted_value(text: &str, key: &str) -> Option<String> {
    let start = text.find(&format!("{key}:"))? + key.len() + 1;
    let rest = text[start..].trim_start();
    let quote = rest
        .chars()
        .next()
        .filter(|quote| "'\"`".contains(*quote))?;
    let value = rest[1..].split(quote).next()?;
    Some(value.to_owned())
}

/// The stages and steps under the headings. Text before the first heading is for people; text
/// under a stage before its first step goes to every step of it.
fn stages(text: &str) -> Vec<Stage> {
    let mut stages: Vec<Stage> = Vec::new();
    let mut shared: Vec<String> = Vec::new();
    let mut has_steps = false;
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        match (!fenced).then(|| heading(line)).flatten() {
            Some((1, title)) => {
                stages.push(Stage {
                    title: title.to_owned(),
                    steps: vec![Step {
                        name: title.to_owned(),
                        prompt: String::new(),
                    }],
                });
                shared.push(String::new());
                has_steps = false;
            }
            Some((2, name)) => {
                if stages.is_empty() {
                    stages.push(Stage {
                        title: String::new(),
                        steps: Vec::new(),
                    });
                    shared.push(String::new());
                }
                if let (Some(stage), Some(common)) = (stages.last_mut(), shared.last_mut()) {
                    if !has_steps {
                        *common = stage.steps.drain(..).map(|step| step.prompt).collect();
                    }
                    stage.steps.push(Step {
                        name: name.to_owned(),
                        prompt: String::new(),
                    });
                }
                has_steps = true;
            }
            _ => {
                let step = stages.last_mut().and_then(|stage| stage.steps.last_mut());
                if let Some(step) = step {
                    step.prompt.push_str(line);
                    step.prompt.push('\n');
                }
            }
        }
    }
    finish(stages, &shared)
}

/// Shared text before each step's own, blank steps and stages dropped.
fn finish(mut stages: Vec<Stage>, shared: &[String]) -> Vec<Stage> {
    for (stage, common) in stages.iter_mut().zip(shared) {
        for step in &mut stage.steps {
            let own = step.prompt.trim();
            step.prompt = match common.trim() {
                _ if own.is_empty() => String::new(),
                "" => own.to_owned(),
                common => format!("{common}\n\n{own}"),
            };
        }
        stage.steps.retain(|step| !step.prompt.trim().is_empty());
    }
    stages.retain(|stage| !stage.steps.is_empty());
    stages
}

fn heading(line: &str) -> Option<(usize, &str)> {
    let level = line
        .chars()
        .take_while(|character| *character == '#')
        .count();
    let title = line[level..].strip_prefix(' ')?.trim();
    (matches!(level, 1 | 2) && !title.is_empty()).then_some((level, title))
}

#[cfg(test)]
mod tests;
