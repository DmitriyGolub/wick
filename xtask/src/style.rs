use std::path::Path;

use crate::lines::rust_files;

const SHORT_NAMES: &[&str] = &[
    "ctx", "cfg", "args", "arg", "msg", "buf", "tmp", "temp", "idx", "res", "req", "resp", "val",
    "err", "dir", "out", "meta", "len", "num", "cnt", "ptr", "str", "s", "e", "i", "j", "k", "n",
    "x", "a", "b", "c", "f", "p", "v",
];

/// No plain `//` comments and no short names in `let` bindings or closure parameters.
pub fn check(root: &Path) -> Result<(), String> {
    let mut errors = Vec::new();
    for base in [root.join("crates"), root.join("xtask")] {
        for file in rust_files(&base) {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let name = file
                .strip_prefix(root)
                .unwrap_or(&file)
                .display()
                .to_string();
            for (index, line) in text.lines().enumerate() {
                if let Some(problem) = problem(line) {
                    errors.push(format!("  {name}:{}: {problem}", index + 1));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn problem(line: &str) -> Option<String> {
    let code = line.trim_start();
    if code.starts_with("//") && !code.starts_with("///") && !code.starts_with("//!") {
        return Some("plain comment; let the names explain or use a doc comment".into());
    }
    let code = without_strings(code);
    bound_names(&code)
        .into_iter()
        .find(|name| SHORT_NAMES.contains(name))
        .map(|name| format!("short name `{name}`; use a full word"))
}

fn without_strings(code: &str) -> String {
    let mut kept = String::with_capacity(code.len());
    let mut inside = false;
    let mut escaped = false;
    for character in code.chars() {
        match character {
            '\\' if inside => escaped = !escaped,
            '"' if !escaped => inside = !inside,
            _ if !inside => kept.push(character),
            _ => escaped = false,
        }
    }
    kept
}

fn bound_names(code: &str) -> Vec<&str> {
    let mut names = Vec::new();
    for (index, _) in code.match_indices("let ") {
        let rest = code[index + 4..].trim_start_matches("mut ");
        names.push(identifier(rest));
    }
    let mut pipes = code.split('|');
    pipes.next();
    while let (Some(inside), Some(_)) = (pipes.next(), pipes.next()) {
        names.extend(
            inside
                .split(',')
                .map(|part| identifier(part.trim().trim_start_matches(['(', '&']))),
        );
    }
    names
}

fn identifier(text: &str) -> &str {
    let end = text.find(|character: char| !character.is_alphanumeric() && character != '_');
    &text[..end.unwrap_or(text.len())]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_plain_comments_and_short_names() {
        assert!(problem("    // explain").is_some());
        assert!(problem("    /// docs").is_none());
        assert!(problem("let ctx = 1;").is_some());
        assert!(problem("items.map(|x| x + 1)").is_some());
        assert!(problem("let context = make(|(left, _)| left)").is_none());
    }
}
