//! Shell commands judged by their parts: which ones only read.

use std::path::Path;

/// Redirects that only hide or merge error output, so they do not make a command unsafe.
const HARMLESS_REDIRECTS: &[&str] = &["2>/dev/null", "2>&1"];

const READ_ONLY_COMMANDS: &[&str] = &[
    "cd",
    "ls",
    "cat",
    "head",
    "tail",
    "wc",
    "rg",
    "grep",
    "pwd",
    "echo",
    "which",
    "file",
    "stat",
    "git status",
    "git diff",
    "git log",
    "git show",
    "git branch",
    "git ls-files",
    "git blame",
    "git rev-parse",
    "git remote -v",
    "git tag --list",
    "gh status",
    "gh auth status",
    "gh pr view",
    "gh pr list",
    "gh pr diff",
    "gh pr checks",
    "gh pr status",
    "gh issue view",
    "gh issue list",
    "gh issue status",
    "gh run view",
    "gh run list",
    "gh repo view",
    "gh release view",
    "gh release list",
    "gh workflow list",
    "gh workflow view",
    "gh search",
];

/// Flags that turn a reading command into one that writes files or runs other programs.
const UNSAFE_FLAGS: &[&str] = &[
    "--pre",
    "--output",
    "--ext-diff",
    "-exec",
    "-execdir",
    "-ok",
    "-okdir",
    "-delete",
    "-fprint",
    "-fprint0",
    "-fprintf",
    "-fls",
];

/// Splits `a && b | c` into simple commands. `None` when the command can't be judged by parts.
pub(super) fn split_command(command: &str) -> Option<Vec<String>> {
    let command = HARMLESS_REDIRECTS
        .iter()
        .fold(command.to_owned(), |command, redirect| {
            command.replace(redirect, "")
        });
    if command.contains("$(")
        || command.contains('`')
        || command.contains('>')
        || command.contains('\n')
    {
        return None;
    }
    let parts: Vec<String> = command
        .split(['|', ';', '&'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect();
    (!parts.is_empty()).then_some(parts)
}

/// A command that only reads: on the list, with no flag that writes or runs something, and no
/// secret file among its words.
pub(super) fn is_read_only(command: &str) -> bool {
    let listed = READ_ONLY_COMMANDS
        .iter()
        .any(|safe| command == *safe || command.starts_with(&format!("{safe} ")))
        || command.starts_with("find ");
    let words: Vec<&str> = command
        .split_whitespace()
        .map(|word| word.trim_matches(['\'', '"']))
        .collect();
    listed
        && !words.iter().any(|word| {
            UNSAFE_FLAGS
                .iter()
                .any(|flag| word == flag || word.starts_with(&format!("{flag}=")))
                || (words.first() == Some(&"git")
                    && words.get(1) == Some(&"branch")
                    && word.starts_with('-'))
                || is_secret_path(word)
        })
}

/// The files `DEFAULT_DENY` keeps from `read`, seen as a word of a command.
pub(crate) fn is_secret_path(word: &str) -> bool {
    let slashed = word.replace('\\', "/");
    let word = slashed.as_str();
    let name = word.rsplit('/').next().unwrap_or(word);
    name.starts_with(".env")
        || name.starts_with("id_")
        || matches!(name, "auth.json" | ".credentials.json" | ".netrc")
        || Path::new(name).extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("pem") || extension.eq_ignore_ascii_case("key")
        })
        || word.contains(".ssh/")
        || word.contains(".aws/")
}
