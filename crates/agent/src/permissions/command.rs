//! Shell commands judged by their parts: which ones only read.

use super::glob;
use super::lists::{CommandLists, is_command, lists};

/// Splits `make && test | less` into simple commands, leaving quoted text whole: `grep 'a|b'` is one
/// command. `None` when the command can't be judged by parts: a substitution, a redirect to a
/// file or a second line outside single quotes.
pub(super) fn split_command(command: &str) -> Option<Vec<String>> {
    let command = lists()
        .harmless_redirects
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
    let lists = lists();
    let words: Vec<&str> = command
        .split_whitespace()
        .map(|word| word.trim_matches(['\'', '"']))
        .collect();
    lists
        .read_only
        .iter()
        .any(|entry| is_command(command, &entry.text))
        && !lacks_output_word(command, &words, lists)
        && !words
            .iter()
            .any(|word| writes_with(command, word, lists) || is_secret_path(word))
}

/// A command such as `pdftotext a.pdf out.txt` that writes a file unless its output word is
/// among its words.
fn lacks_output_word(command: &str, words: &[&str], lists: &CommandLists) -> bool {
    lists
        .output_word
        .iter()
        .any(|(program, word)| is_command(command, program) && !words.contains(&word.as_str()))
}

/// A word that makes `command` write or run something: a flag that does so for any command,
/// or one that does for this command.
fn writes_with(command: &str, word: &str, lists: &CommandLists) -> bool {
    lists
        .unsafe_flags
        .iter()
        .any(|flag| word == flag || word.starts_with(&format!("{flag}=")))
        || lists.writing_flags.iter().any(|(program, flags)| {
            is_command(command, program) && flags.iter().any(|flag| word.starts_with(flag.as_str()))
        })
}

/// A word of a command that names a file `read` keeps closed: a secret file name or a file in
/// a secret folder, case ignored.
pub(crate) fn is_secret_path(word: &str) -> bool {
    let lists = lists();
    let path = word.replace('\\', "/").to_lowercase();
    let name = path.rsplit('/').next().unwrap_or(&path);
    lists
        .secret_names
        .iter()
        .any(|pattern| glob::matches(&pattern.to_lowercase(), name))
        || lists
            .secret_folders
            .iter()
            .any(|folder| path.contains(&format!("{}/", folder.to_lowercase())))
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
        assert!(!is_read_only("git branch -D main"));
        assert!(is_read_only("git branch"));
        assert!(!is_read_only("find . -delete"));
        assert!(!is_read_only("cat ~/.ssh/config"));
        assert!(!is_read_only("cat KEYS/Server.PEM"));
        assert!(is_read_only("pdftotext a.pdf -"));
    }
}
