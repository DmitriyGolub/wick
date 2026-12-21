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
    "sort",
    "uniq",
    "cut",
    "tr",
    "nl",
    "diff",
    "du",
    "tree",
    "basename",
    "dirname",
    "realpath",
    "jq",
    "column",
    "pdfinfo",
    "pdftotext",
    "pdffonts",
    "shasum",
    "md5",
    "date",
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

/// Splits `make && test | less` into simple commands, leaving quoted text whole: `grep 'a|b'` is one
/// command. `None` when the command can't be judged by parts: a substitution, a redirect to a
/// file or a second line outside single quotes.
pub(super) fn split_command(command: &str) -> Option<Vec<String>> {
    let command = HARMLESS_REDIRECTS
        .iter()
        .fold(command.to_owned(), |command, redirect| {
            command.replace(redirect, "")
        });
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut previous = ' ';
    for character in command.chars() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some('\''), _) => {}
            (Some(_), '`') | (None, '`' | '>' | '\n') => return None,
            (Some(_) | None, '(') if previous == '$' => return None,
            (None, '\'' | '"') => quote = Some(character),
            (None, '|' | ';' | '&') => {
                parts.push(std::mem::take(&mut current));
                previous = character;
                continue;
            }
            _ => {}
        }
        current.push(character);
        previous = character;
    }
    if quote.is_some() {
        return None;
    }
    parts.push(current);
    let parts: Vec<String> = parts
        .iter()
        .map(|part| part.trim().to_owned())
        .filter(|part| !part.is_empty())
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
    let writes_a_file = words.first() == Some(&"pdftotext") && !words.contains(&"-");
    listed
        && !writes_a_file
        && !words.iter().any(|word| {
            UNSAFE_FLAGS
                .iter()
                .any(|flag| word == flag || word.starts_with(&format!("{flag}=")))
                || (words.first() == Some(&"git")
                    && words.get(1) == Some(&"branch")
                    && word.starts_with('-'))
                || (words.first() == Some(&"sort") && word.starts_with("-o"))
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

/// Programs that crash inside the macOS sandbox instead of failing cleanly: app bundles and
/// browsers, which need their own profile folders and services. Started in the sandbox they
/// abort and macOS shows a crash dialog, so wick asks to run them outside it from the start.
const NEEDS_OWN_PROCESS: &[&str] = &[
    ".app/Contents/MacOS/",
    "google-chrome",
    "chromium",
    "playwright",
    "puppeteer",
];

/// True on macOS when `command` starts a browser or an app bundle.
pub fn starts_an_app(command: &str) -> bool {
    cfg!(target_os = "macos") && {
        let lowered = command.to_ascii_lowercase();
        NEEDS_OWN_PROCESS
            .iter()
            .any(|sign| lowered.contains(&sign.to_ascii_lowercase()))
    }
}

#[cfg(all(test, target_os = "macos"))]
mod app_tests {
    use super::starts_an_app;

    #[test]
    fn browsers_and_app_bundles_leave_the_sandbox() {
        assert!(starts_an_app(
            "\"/Applications/Google Chrome.app/Contents/MacOS/Google Chrome\" --headless --print-to-pdf=a.pdf a.html"
        ));
        assert!(starts_an_app("npx playwright test"));
        assert!(!starts_an_app("cargo test"));
        assert!(!starts_an_app("pandoc a.html -o a.pdf"));
    }
}

#[cfg(test)]
mod split_tests {
    use super::{is_read_only, split_command};

    #[test]
    fn quoted_pipes_and_angle_brackets_stay_in_one_command() {
        let command = "pdftotext -bbox a.pdf - | grep -E 'СДЕЛАНО|ВЕС' | head -20; echo ---";
        assert_eq!(
            split_command(command).unwrap(),
            [
                "pdftotext -bbox a.pdf -",
                "grep -E 'СДЕЛАНО|ВЕС'",
                "head -20",
                "echo ---"
            ]
        );
        assert_eq!(split_command("grep -n '<td>' a.html").unwrap().len(), 1);
        assert_eq!(split_command("echo a > out.txt"), None);
        assert_eq!(split_command("echo \"$(cat x)\""), None);
        assert_eq!(split_command("echo 'it''s"), None);
        assert!(
            split_command(command)
                .unwrap()
                .iter()
                .all(|part| is_read_only(part))
        );
        assert!(!is_read_only("pdftotext a.pdf out.txt"));
        assert!(!is_read_only("sort -o out.txt in.txt"));
    }
}
