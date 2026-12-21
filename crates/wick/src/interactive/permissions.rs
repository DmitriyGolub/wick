//! `/permissions`: the mode and every rule with where it came from, and `rm N` to take back a
//! grant made with "always".

use wick_agent::permissions::{Listed, ListedCommands, Source};

use super::Interface;

const SOURCE_WIDTH: usize = 6;

/// `/permissions` lists, `/permissions rm N` removes grant N.
pub fn command(interface: &mut Interface, rest: Option<&str>) {
    let words: Vec<&str> = rest.unwrap_or_default().split_whitespace().collect();
    match words.as_slice() {
        [] => list(interface),
        ["rm" | "remove", number] => match number.parse() {
            Ok(number) => remove(interface, number),
            Err(_) => interface.say(&format!("{number} is not a number; /permissions rm N")),
        },
        _ => interface.say("use /permissions, or /permissions rm N to take back a grant"),
    }
}

fn list(interface: &mut Interface) {
    let Some(session) = interface.session.as_ref() else {
        return;
    };
    let listed = session.agent.permissions.listed();
    let commands = session.agent.permissions.listed_commands();
    let mode = interface.modes.current.clone();
    interface.say(&format!("mode {mode} · Shift+Tab or /mode changes it"));
    for line in rows(&listed) {
        interface.say(&line);
    }
    if listed
        .iter()
        .any(|rule| matches!(rule.source, Source::Project | Source::Session))
    {
        interface.say("/permissions rm N takes back a project grant or a grant of this session");
    }
    for line in command_rows(&commands) {
        interface.say(&line);
    }
    interface.finished.push(String::new());
}

/// One numbered line per rule: the list it is in, the rule, where it came from.
fn rows(listed: &[Listed]) -> Vec<String> {
    let widest = listed
        .iter()
        .map(|rule| rule.rule.chars().count())
        .max()
        .unwrap_or(0);
    let digits = listed.len().to_string().len();
    listed
        .iter()
        .enumerate()
        .map(|(index, rule)| {
            format!(
                "{:>digits$}  {:<SOURCE_WIDTH$}{:<widest$}  {}",
                index + 1,
                rule.list,
                rule.rule,
                rule.source.name()
            )
        })
        .collect()
}

/// One line per command list and source: `network · config: deploy pull`.
fn command_rows(listed: &[ListedCommands]) -> Vec<String> {
    listed
        .iter()
        .map(|row| {
            format!(
                "{} · {}: {}",
                row.list,
                row.source.name(),
                row.entries.join(", ")
            )
        })
        .collect()
}

fn remove(interface: &mut Interface, number: usize) {
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let removed = match session.agent.permissions.remove(number) {
        Ok(removed) => removed,
        Err(problem) => {
            interface.say(&problem);
            return;
        }
    };
    if removed.source == Source::Project {
        let file = crate::paths::Paths::detect().config_file();
        let project = crate::trust::project_folder(&interface.root);
        if let Err(problem) = crate::config::grants::forget(&file, &project, &removed.rule) {
            interface.say(&format!("removed for this session only: {problem}"));
            return;
        }
    }
    interface.say(&format!(
        "removed {} ({})",
        removed.rule,
        removed.source.name()
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_line_up_under_each_other() {
        let rule = |list, rule: &str, source| Listed {
            list,
            rule: rule.into(),
            source,
        };
        let listed = [
            rule("deny", "read(**/.env*)", Source::BuiltIn),
            rule("allow", "bash(npm run *)", Source::Project),
        ];
        assert_eq!(
            rows(&listed),
            [
                "1  deny  read(**/.env*)   built in",
                "2  allow bash(npm run *)  project grant",
            ]
        );
    }

    #[test]
    fn command_lists_show_their_source() {
        let listed = [ListedCommands {
            list: "read only",
            source: Source::Config,
            entries: vec!["mytool status".into(), "make -n".into()],
        }];
        assert_eq!(
            command_rows(&listed),
            ["read only · config: mytool status, make -n"]
        );
    }
}
