use std::path::Path;
use std::time::SystemTime;

use ignore::WalkBuilder;
use ignore::overrides::{Override, OverrideBuilder};
use serde_json::Value;

use crate::{ToolContext, ToolOutput};

const MAX_FILES: usize = 500;

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let Some(pattern) = arguments["pattern"].as_str() else {
        return ToolOutput::error("pattern is required");
    };
    let base = arguments["path"]
        .as_str()
        .map_or_else(|| context.root.clone(), |path| context.resolve(path));
    let filter = match overrides(&base, pattern) {
        Ok(filter) => filter,
        Err(error) => return ToolOutput::error(error),
    };
    let mut files: Vec<(SystemTime, String)> = walk(&base, names_hidden(pattern))
        .filter(|entry| entry.path().is_file())
        .filter(|entry| filter.matched(entry.path(), false).is_whitelist())
        .map(|entry| {
            let modified = entry
                .metadata()
                .ok()
                .and_then(|metadata| metadata.modified().ok());
            (
                modified.unwrap_or(SystemTime::UNIX_EPOCH),
                context.show(entry.path()),
            )
        })
        .collect();
    if files.is_empty() {
        return ToolOutput::ok("no files");
    }
    files.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));
    let total = files.len();
    let mut output: Vec<String> = files
        .into_iter()
        .take(MAX_FILES)
        .map(|(_, path)| path)
        .collect();
    if total > MAX_FILES {
        output.push(format!("… {total} files, showing the newest {MAX_FILES}"));
    }
    ToolOutput::ok(output.join("\n"))
}

/// Files under `root` that the ignore and hidden rules let through, relative to it, at most
/// `limit` of them; for `@` mentions in the interface.
pub fn project_files(root: &Path, limit: usize) -> Vec<String> {
    WalkBuilder::new(root)
        .build()
        .flatten()
        .filter(|entry| entry.file_type().is_some_and(|kind| kind.is_file()))
        .filter_map(|entry| {
            entry
                .path()
                .strip_prefix(root)
                .ok()
                .map(|path| path.to_string_lossy().replace('\\', "/"))
        })
        .take(limit)
        .collect()
}

/// Files and folders under `base` that `.gitignore` and `.ignore` files let through, also
/// outside a git repository; hidden ones only with `hidden`, and never `.git`.
pub fn walk(base: &Path, hidden: bool) -> impl Iterator<Item = ignore::DirEntry> {
    WalkBuilder::new(base)
        .hidden(!hidden)
        .require_git(false)
        .filter_entry(|entry| entry.file_name() != ".git")
        .build()
        .flatten()
}

/// A pattern such as `.github/**/*.yml` or `**/.env*` asks for hidden files by name.
pub fn names_hidden(pattern: &str) -> bool {
    pattern
        .split('/')
        .any(|part| part.starts_with('.') && part != "." && part != "..")
}

pub fn overrides(base: &Path, pattern: &str) -> Result<Override, String> {
    let mut builder = OverrideBuilder::new(base);
    builder
        .add(pattern)
        .map_err(|error| format!("bad glob: {error}"))?;
    builder
        .build()
        .map_err(|error| format!("bad glob: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn found(root: &Path, arguments: &Value) -> String {
        let context = ToolContext::new(root.to_path_buf(), root.join("spill"));
        run(arguments, &context).text
    }

    #[test]
    fn keeps_to_gitignore_without_git_and_finds_hidden_files_by_name() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for folder in ["src", "node_modules/pkg", ".github", ".git"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        std::fs::write(root.join(".gitignore"), "node_modules/\n").unwrap();
        for file in [
            "src/b.js",
            "src/a.js",
            "node_modules/pkg/m.js",
            ".github/ci.yml",
            ".git/x.js",
        ] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        let filetime = std::time::SystemTime::UNIX_EPOCH;
        for file in ["src/b.js", "src/a.js"] {
            std::fs::File::options()
                .write(true)
                .open(root.join(file))
                .unwrap()
                .set_modified(filetime)
                .unwrap();
        }
        assert_eq!(
            found(root, &json!({"pattern": "**/*.js"})),
            "src/a.js\nsrc/b.js"
        );
        assert_eq!(found(root, &json!({"pattern": "*.yml"})), "no files");
        assert_eq!(
            found(root, &json!({"pattern": ".github/*.yml"})),
            ".github/ci.yml"
        );
        assert_eq!(found(root, &json!({"pattern": "**/.git*"})), ".gitignore");
        assert_eq!(
            found(
                root,
                &json!({"pattern": "*.js", "path": "node_modules/pkg"})
            ),
            "node_modules/pkg/m.js"
        );
    }
}
