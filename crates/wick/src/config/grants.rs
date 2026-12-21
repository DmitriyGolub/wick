//! Saves and removes the rules granted with "always in this project". They go to
//! `[projects."/path".permissions] allow` in the user config; the rest of the file, comments
//! included, stays as it was.

use std::path::Path;

use super::Config;

/// Adds `rule` to the project's saved rules, unless it is there already.
pub fn save(file: &Path, project: &Path, rule: &str) -> Result<(), String> {
    update(file, project, |rules| {
        if !rules.iter().any(|saved| saved == rule) {
            rules.push(rule.to_owned());
        }
    })
}

/// Removes `rule` from the project's saved rules.
pub fn forget(file: &Path, project: &Path, rule: &str) -> Result<(), String> {
    update(file, project, |rules| rules.retain(|saved| saved != rule))
}

fn update(
    file: &Path,
    project: &Path,
    change: impl FnOnce(&mut Vec<String>),
) -> Result<(), String> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(format!("{}: {error}", file.display())),
    };
    let key = project.display().to_string();
    let mut rules = saved(&text, &key).map_err(|error| format!("{}: {error}", file.display()))?;
    change(&mut rules);
    let updated = rewrite(&text, &key, &rules);
    if saved(&updated, &key).ok().as_ref() != Some(&rules) {
        return Err(format!(
            "cannot update {}; add the rule under [projects.{}.permissions] by hand",
            file.display(),
            quoted(&key)
        ));
    }
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("{}: {error}", folder.display()))?;
    }
    std::fs::write(file, updated).map_err(|error| format!("{}: {error}", file.display()))
}

fn saved(text: &str, key: &str) -> Result<Vec<String>, String> {
    let config: Config = toml::from_str(text).map_err(|error| error.to_string())?;
    Ok(config
        .projects
        .get(key)
        .map_or_else(Vec::new, |project| project.permissions.allow.clone()))
}

/// A TOML basic string; JSON's escapes are a subset of TOML's.
fn quoted(text: &str) -> String {
    serde_json::to_string(text).unwrap_or_else(|_| format!("\"{text}\""))
}

/// `text` with the project's `allow` line set to `rules`: in place when the table is there,
/// else in a new table at the end.
fn rewrite(text: &str, key: &str, rules: &[String]) -> String {
    let header = format!("[projects.{}.permissions]", quoted(key));
    let shown: Vec<String> = rules.iter().map(|rule| quoted(rule)).collect();
    let allow = format!("allow = [{}]", shown.join(", "));
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let Some(start) = lines.iter().position(|line| line.trim() == header) else {
        if rules.is_empty() {
            return text.to_owned();
        }
        let mut updated = text.to_owned();
        if !updated.is_empty() {
            if !updated.ends_with('\n') {
                updated.push('\n');
            }
            updated.push('\n');
        }
        return format!("{updated}{header}\n{allow}\n");
    };
    let end = lines[start + 1..]
        .iter()
        .position(|line| line.trim_start().starts_with('['))
        .map_or(lines.len(), |offset| start + 1 + offset);
    match (start + 1..end).find(|index| is_allow_key(&lines[*index])) {
        Some(first) => {
            let last = array_end(&lines, first)
                .min(end.saturating_sub(1))
                .max(first);
            if rules.is_empty() {
                lines.drain(first..=last);
            } else {
                lines.splice(first..=last, [allow]);
            }
        }
        None if rules.is_empty() => {}
        None => lines.insert(start + 1, allow),
    }
    if rules.is_empty() {
        drop_empty_table(&mut lines, start);
    }
    let mut updated = lines.join("\n");
    updated.push('\n');
    updated
}

/// Removes the table whose header is on line `start` when nothing but blank lines is left in
/// it; a table at the end takes the blank line before it along.
fn drop_empty_table(lines: &mut Vec<String>, start: usize) {
    let end = lines[start + 1..]
        .iter()
        .position(|line| line.trim_start().starts_with('['))
        .map_or(lines.len(), |offset| start + 1 + offset);
    if lines[start + 1..end]
        .iter()
        .any(|line| !line.trim().is_empty())
    {
        return;
    }
    let last = end == lines.len();
    let from = if last && start > 0 && lines[start - 1].trim().is_empty() {
        start - 1
    } else {
        start
    };
    lines.drain(from..end);
}

fn is_allow_key(line: &str) -> bool {
    line.trim_start()
        .strip_prefix("allow")
        .is_some_and(|rest| rest.trim_start().starts_with('='))
}

/// The line where the array that starts on line `first` closes, brackets in strings skipped.
fn array_end(lines: &[String], first: usize) -> usize {
    let mut depth = 0_i32;
    let mut opened = false;
    for (index, line) in lines.iter().enumerate().skip(first) {
        let mut quote = None;
        let mut escaped = false;
        for character in line.chars() {
            match (quote, character) {
                (Some('"'), '\\') if !escaped => {
                    escaped = true;
                    continue;
                }
                (Some(open), _) if character == open && !escaped => quote = None,
                (None, '"' | '\'') => quote = Some(character),
                (None, '#') => break,
                (None, '[') => {
                    depth += 1;
                    opened = true;
                }
                (None, ']') => depth -= 1,
                _ => {}
            }
            escaped = false;
        }
        if opened && depth <= 0 {
            return index;
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJECT: &str = "/work/app";

    fn saved_in(file: &Path) -> Vec<String> {
        saved(&std::fs::read_to_string(file).unwrap(), PROJECT).unwrap()
    }

    #[test]
    fn a_grant_goes_into_its_own_table_and_keeps_the_rest_of_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("config.toml");
        let mine = "# my settings\nmodel = \"local/qwen\"\n\n[permissions]\nmode = \"ask\"\n";
        std::fs::write(&file, mine).unwrap();
        let project = Path::new(PROJECT);
        save(&file, project, "bash(cargo test *)").unwrap();
        save(&file, project, "edit(src/main.rs)").unwrap();
        save(&file, project, "bash(cargo test *)").unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with(mine));
        assert!(text.ends_with(
            "[projects.\"/work/app\".permissions]\nallow = [\"bash(cargo test *)\", \"edit(src/main.rs)\"]\n"
        ));
        forget(&file, project, "bash(cargo test *)").unwrap();
        assert_eq!(saved_in(&file), ["edit(src/main.rs)"]);
        let config = super::super::load(&file).unwrap();
        assert_eq!(config.project_grants(project), ["edit(src/main.rs)"]);
    }

    #[test]
    fn forgetting_the_last_rule_removes_the_empty_table() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("config.toml");
        let mine = "model = \"local/qwen\"\n";
        std::fs::write(&file, mine).unwrap();
        let project = Path::new(PROJECT);
        save(&file, project, "bash(ls *)").unwrap();
        forget(&file, project, "bash(ls *)").unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), mine);
        let between = "[projects.\"/work/app\".permissions]\nallow = [\"bash(ls *)\"]\n\n[sandbox]\nnetwork = false\n";
        assert_eq!(
            rewrite(between, PROJECT, &[]),
            "[sandbox]\nnetwork = false\n"
        );
        let with_more = "[projects.\"/work/app\".permissions]\nmode = \"ask\"\nallow = [\"x\"]\n";
        assert_eq!(
            rewrite(with_more, PROJECT, &[]),
            "[projects.\"/work/app\".permissions]\nmode = \"ask\"\n"
        );
        assert_eq!(rewrite(mine, PROJECT, &[]), mine);
    }

    #[test]
    fn a_table_written_by_hand_is_updated_in_place() {
        let text = "[projects.\"/work/app\".permissions]\nallow = [\n  \"bash(make *)\", # build\n  \"read(]x)\",\n]\n\n[sandbox]\nnetwork = false\n";
        let rules = ["bash(make *)".to_owned(), "bash(ls *)".to_owned()];
        let updated = rewrite(text, PROJECT, &rules);
        assert_eq!(
            updated,
            "[projects.\"/work/app\".permissions]\nallow = [\"bash(make *)\", \"bash(ls *)\"]\n\n[sandbox]\nnetwork = false\n"
        );
    }

    #[test]
    fn a_file_it_cannot_update_safely_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("config.toml");
        let mine = "[projects]\n\"/work/app\" = { permissions = { allow = [\"bash(make *)\"] } }\n";
        std::fs::write(&file, mine).unwrap();
        let error = save(&file, Path::new(PROJECT), "bash(ls *)").unwrap_err();
        assert!(error.contains("by hand"), "{error}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), mine);
    }
}
