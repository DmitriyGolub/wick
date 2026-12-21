//! The user's rules for the model: files in the home folder first, then one file per project
//! folder, with the files they import through `@path` after each.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// Per folder, the first of these that exists; `AGENTS.override.md` replaces `AGENTS.md` there,
/// as in Codex.
const RULE_FILES: &[&str] = &["AGENTS.override.md", "AGENTS.md", "CLAUDE.md"];
const PROJECT_LIMIT: usize = 32 * 1024;
const USER_LIMIT: usize = 16 * 1024;
/// How deep `@path` imports follow other imports; Claude Code goes to five.
const IMPORT_DEPTH: usize = 3;
/// The most read from one imported file.
const IMPORT_LIMIT: usize = 16 * 1024;

/// Where the rules come from: the user's own files, which may not exist, and the folders an
/// import may reach.
#[derive(Debug, Clone, Default)]
pub struct RuleSources {
    pub user_files: Vec<PathBuf>,
    pub home: Option<PathBuf>,
}

/// One rule file as it goes into the prompt.
struct RuleText {
    path: PathBuf,
    shown: String,
    text: String,
}

/// A rule file that goes into the prompt, for `/memory` and `/context`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleFile {
    pub path: PathBuf,
    /// The path from the repository root, or from home as `~/`.
    pub shown: String,
    /// Whether another rule file pulled it in with `@path`.
    pub imported: bool,
    pub characters: usize,
}

/// The user's rules, then the project's: one file per folder from the repository root down to
/// `root`, outer first, so the nearest folder has the last word (agents.md, Codex).
pub fn rules(root: &Path, sources: &RuleSources) -> String {
    let (user, project) = read_all(root, sources);
    let labelled = user.len() + project.len() > 1;
    let parts = [
        cut(&join(&user, labelled), USER_LIMIT, "user rules"),
        cut(&join(&project, labelled), PROJECT_LIMIT, "rules"),
    ];
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Every file [`rules`] reads, in the same order, imports after the file that names them.
pub fn rule_files(root: &Path, sources: &RuleSources) -> Vec<RuleFile> {
    let (user, project) = read_all(root, sources);
    let firsts: Vec<PathBuf> = sources
        .user_files
        .iter()
        .cloned()
        .chain(project_files(root))
        .collect();
    user.into_iter()
        .chain(project)
        .map(|file| RuleFile {
            imported: !firsts.contains(&file.path),
            characters: file.text.chars().count(),
            path: file.path,
            shown: file.shown,
        })
        .collect()
}

/// The rule file of each folder from the repository root down to `root`, outer first.
pub fn project_files(root: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<&Path> = up_to_repository(root).collect();
    folders.reverse();
    folders
        .iter()
        .filter_map(|folder| {
            RULE_FILES
                .iter()
                .map(|name| folder.join(name))
                .find(|path| path.is_file())
        })
        .collect()
}

fn read_all(root: &Path, sources: &RuleSources) -> (Vec<RuleText>, Vec<RuleText>) {
    let top = repository_top(root);
    let reader = Reader {
        top,
        home: sources.home.as_deref(),
    };
    let user = sources
        .user_files
        .iter()
        .flat_map(|path| reader.with_imports(path))
        .collect();
    let project = project_files(root)
        .iter()
        .flat_map(|path| reader.with_imports(path))
        .collect();
    (user, project)
}

/// The top of the git repository around `root`, or `root` itself outside one.
pub fn repository_top(root: &Path) -> &Path {
    root.ancestors()
        .find(|folder| folder.join(".git").exists())
        .unwrap_or(root)
}

/// `root` and the folders above it up to the top of its git repository.
pub fn up_to_repository(root: &Path) -> impl Iterator<Item = &Path> {
    let top = repository_top(root);
    root.ancestors()
        .take_while(move |folder| folder.starts_with(top))
}

struct Reader<'paths> {
    top: &'paths Path,
    home: Option<&'paths Path>,
}

impl Reader<'_> {
    /// The file, then every file it imports, depth first, each once.
    fn with_imports(&self, path: &Path) -> Vec<RuleText> {
        let mut seen = BTreeSet::new();
        let mut found = Vec::new();
        self.collect(path, 0, &mut seen, &mut found);
        found
    }

    fn collect(
        &self,
        path: &Path,
        depth: usize,
        seen: &mut BTreeSet<PathBuf>,
        found: &mut Vec<RuleText>,
    ) {
        let Ok(canonical) = path.canonicalize() else {
            return;
        };
        if !seen.insert(canonical.clone()) {
            return;
        }
        let Some(text) = read_capped(
            &canonical,
            if depth == 0 { usize::MAX } else { IMPORT_LIMIT },
        ) else {
            return;
        };
        let imports = if depth < IMPORT_DEPTH {
            imported_paths(&text)
        } else {
            Vec::new()
        };
        found.push(RuleText {
            path: path.to_path_buf(),
            shown: self.shown(path),
            text,
        });
        let folder = path.parent().unwrap_or(self.top);
        for wanted in imports {
            if let Some(target) = self.resolve(folder, &wanted) {
                self.collect(&target, depth + 1, seen, found);
            }
        }
    }

    /// `wanted` relative to `folder`, or to home with `~/`, when it lands in the project or
    /// the home folder and is not a file `read` keeps secret.
    fn resolve(&self, folder: &Path, wanted: &str) -> Option<PathBuf> {
        let path = match wanted.strip_prefix("~/") {
            Some(rest) => self.home?.join(rest),
            None => folder.join(wanted),
        };
        let canonical = path.canonicalize().ok()?;
        let top = self.top.canonicalize().ok()?;
        let home = self.home.and_then(|home| home.canonicalize().ok());
        let allowed =
            canonical.starts_with(&top) || home.is_some_and(|home| canonical.starts_with(home));
        let secret = crate::permissions::is_secret_path(&canonical.to_string_lossy());
        (allowed && !secret && canonical.is_file()).then_some(path)
    }

    /// The path from the repository root, or from home as `~/`.
    fn shown(&self, path: &Path) -> String {
        let shown = if let Ok(inside) = path.strip_prefix(self.top) {
            inside.to_string_lossy().into_owned()
        } else if let Some(inside) = self.home.and_then(|home| path.strip_prefix(home).ok()) {
            format!("~/{}", inside.to_string_lossy())
        } else {
            path.to_string_lossy().into_owned()
        };
        shown.replace('\\', "/")
    }
}

fn read_capped(path: &Path, limit: usize) -> Option<String> {
    let mut text = std::fs::read_to_string(path).ok()?;
    if text.len() > limit {
        text.truncate(text.floor_char_boundary(limit));
        text.push_str("\n[file cut]");
    }
    Some(text)
}

/// The `@path` words of a rule file, outside code blocks and code spans, as Claude Code reads
/// them: `@docs/style.md`, `@~/.claude/mine.md`.
fn imported_paths(text: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut in_block = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_block = !in_block;
            continue;
        }
        if in_block {
            continue;
        }
        let outside_spans = line.split('`').step_by(2);
        for part in outside_spans {
            paths.extend(part.split_whitespace().filter_map(import_word));
        }
    }
    paths
}

fn import_word(word: &str) -> Option<String> {
    let path = word
        .strip_prefix('@')?
        .trim_end_matches(['.', ',', ';', ':', ')', '!', '?']);
    let looks_like_file = path.contains('/') || path.contains('.');
    (looks_like_file && !path.is_empty()).then(|| path.to_owned())
}

fn join(files: &[RuleText], labelled: bool) -> String {
    files
        .iter()
        .map(|file| {
            if labelled {
                format!("# {}\n\n{}", file.shown, file.text.trim_end())
            } else {
                file.text.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn cut(text: &str, limit: usize, what: &str) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let kept = &text[..text.floor_char_boundary(limit)];
    format!("{kept}\n[{what} cut at {} KB]", limit / 1024)
}

#[cfg(test)]
mod tests;
