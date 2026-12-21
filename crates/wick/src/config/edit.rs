//! Small changes to the user config that keep everything else in it as written: comments, order
//! and the other tables.

use std::path::Path;

/// Sets `key` under `[table]` to `value`, a TOML literal, or removes it when `value` is
/// `None`, and saves the file. The result must still read as a config, else the file stays as
/// it was and the error says what to edit.
pub fn write(path: &Path, table: &str, key: &str, value: Option<&str>) -> Result<(), String> {
    let text = read(path)?;
    save(path, &set(&text, table, key, value))
}

/// `[model] effort`, where `model = "provider/model"` first becomes `[model] name`.
pub fn write_effort(path: &Path, name: Option<&str>, value: Option<&str>) -> Result<(), String> {
    let mut text = read(path)?;
    if let Some(name) = name {
        text = remove_top_level(&text, "model");
        text = set(&text, "model", "name", Some(&quoted(name)));
    }
    save(path, &set(&text, "model", "effort", value))
}

/// A TOML string.
pub fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A TOML array of strings.
pub fn string_list(items: &[String]) -> String {
    let quoted: Vec<String> = items.iter().map(|item| quoted(item)).collect();
    format!("[{}]", quoted.join(", "))
}

fn read(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(format!("{}: {error}", path.display())),
    }
}

fn save(path: &Path, text: &str) -> Result<(), String> {
    if let Err(error) = toml::from_str::<super::Config>(text) {
        return Err(format!(
            "could not change {} by itself ({}); edit it by hand",
            path.display(),
            error.message()
        ));
    }
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| format!("{}: {error}", path.display()))?;
    }
    std::fs::write(path, text).map_err(|error| format!("{}: {error}", path.display()))
}

/// The text with `key = value` in `[table]`: the old line replaced, or a new one at the end of
/// the table, or a new table at the end of the file. No value removes the line.
fn set(text: &str, table: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let header = format!("[{table}]");
    let start = lines.iter().position(|line| is_header(line, &header));
    let Some(value) = value else {
        if let Some(start) = start {
            let end = table_end(&lines, start);
            if let Some(found) = (start + 1..end).find(|index| has_key(&lines[*index], key)) {
                lines.remove(found);
            }
        }
        return joined(&lines);
    };
    let entry = format!("{key} = {value}");
    let Some(start) = start else {
        if lines.last().is_some_and(|line| !line.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push(header);
        lines.push(entry);
        return joined(&lines);
    };
    let end = table_end(&lines, start);
    if let Some(found) = (start + 1..end).find(|index| has_key(&lines[*index], key)) {
        lines[found] = entry;
    } else {
        let last = (start..end)
            .rev()
            .find(|index| !lines[*index].trim().is_empty())
            .unwrap_or(start);
        lines.insert(last + 1, entry);
    }
    joined(&lines)
}

/// The line after the last one of the table whose header is at `start`.
fn table_end(lines: &[String], start: usize) -> usize {
    lines[start + 1..]
        .iter()
        .position(|line| line.trim_start().starts_with('['))
        .map_or(lines.len(), |offset| start + 1 + offset)
}

/// The text without a `key = …` line above the first table.
fn remove_top_level(text: &str, key: &str) -> String {
    let mut in_table = false;
    let lines: Vec<String> = text
        .lines()
        .filter(|line| {
            in_table = in_table || line.trim_start().starts_with('[');
            in_table || !has_key(line, key)
        })
        .map(str::to_owned)
        .collect();
    joined(&lines)
}

fn is_header(line: &str, header: &str) -> bool {
    let line = line.trim();
    line.strip_prefix(header)
        .is_some_and(|rest| rest.trim().is_empty() || rest.trim_start().starts_with('#'))
}

fn has_key(line: &str, key: &str) -> bool {
    line.trim_start()
        .strip_prefix(key)
        .is_some_and(|rest| rest.trim_start().starts_with('='))
}

fn joined(lines: &[String]) -> String {
    let mut text = lines.join("\n");
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_a_value_and_keeps_the_rest() {
        let text = "# mine\nmodel = \"a/b\"\n\n[interface]\ntheme = \"dark\" # old\n\n[web]\nfetch = true\n";
        assert_eq!(
            set(text, "interface", "theme", Some("\"light\"")),
            "# mine\nmodel = \"a/b\"\n\n[interface]\ntheme = \"light\"\n\n[web]\nfetch = true\n"
        );
    }

    #[test]
    fn adds_a_key_to_its_table_or_a_new_table() {
        let text = "[interface]\ntheme = \"dark\"\n\n[web]\nfetch = true";
        assert_eq!(
            set(text, "interface", "notify", Some("\"bel\"")),
            "[interface]\ntheme = \"dark\"\nnotify = \"bel\"\n\n[web]\nfetch = true\n"
        );
        assert_eq!(
            set("model = \"a/b\"", "limits", "compact_at", Some("0.8")),
            "model = \"a/b\"\n\n[limits]\ncompact_at = 0.8\n"
        );
        assert_eq!(
            set("", "interface", "theme", Some("\"ansi\"")),
            "[interface]\ntheme = \"ansi\"\n"
        );
        assert_eq!(
            set(
                "[limits]\ncompact_at = 0.8\nkeep_sessions_days = 3\n",
                "limits",
                "compact_at",
                None
            ),
            "[limits]\nkeep_sessions_days = 3\n"
        );
    }

    #[test]
    fn a_model_line_becomes_a_table_for_the_effort() {
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().join("config.toml");
        std::fs::write(
            &path,
            "model = \"fake/fake\"\n[providers.fake]\nbase_url = \"x\"\n",
        )
        .expect("write config");
        write_effort(&path, Some("fake/fake"), Some("\"high\"")).expect("effort saved");
        let config = crate::config::load(&path).expect("still a config");
        assert_eq!(config.model_name(), Some("fake/fake"));
        assert!(matches!(config.effort(), Ok(Some(_))));
    }

    #[test]
    fn a_change_that_breaks_the_file_is_refused() {
        let folder = tempfile::tempdir().expect("temporary folder");
        let path = folder.path().join("config.toml");
        std::fs::write(&path, "interface = 3\n").expect("write config");
        assert!(write(&path, "interface", "theme", Some("\"dark\"")).is_err());
        assert_eq!(
            std::fs::read_to_string(&path).expect("read config"),
            "interface = 3\n"
        );
    }
}
