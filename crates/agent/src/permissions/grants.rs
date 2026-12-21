//! Rules the user granted by answering a question, and the list `/permissions` shows.

use std::path::Path;

use serde_json::Value;

use super::command::{is_read_only, split_command};
use super::rule::{Rule, always_pattern, command_prefix, parse, show, writes_outside};
use super::{Kind, Permissions, default_deny};

/// Where a rule came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// wick's own: the `deny` rules for secrets and the lists of `defaults.toml`.
    BuiltIn,
    /// `[permissions]` in the user config.
    Config,
    /// Saved with "always in this project", kept in the user config per project.
    Project,
    /// Granted with "always" until the session ends.
    Session,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Self::BuiltIn => "built in",
            Self::Config => "config",
            Self::Project => "project grant",
            Self::Session => "this session",
        }
    }
}

/// One rule as `/permissions` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// `allow`, `ask` or `deny`.
    pub list: &'static str,
    pub rule: String,
    pub source: Source,
}

/// The rules "always" would add for this call, one per line, or `None` when no rule can spare
/// the question: a command outside the sandbox, a write outside the project, a blank command.
pub fn always_rule(tool: &str, arguments: &Value, root: &Path) -> Option<String> {
    let rules = always_rules(tool, arguments, root);
    (!rules.is_empty()).then(|| rules.join("\n"))
}

/// Every rule "always" adds: a command `a && b` is judged part by part, so each part that would
/// still ask gets its own `bash(prefix *)`; `cd` and read-only parts need none.
pub fn always_rules(tool: &str, arguments: &Value, root: &Path) -> Vec<String> {
    let Some(first) = single_rule(tool, arguments, root) else {
        return Vec::new();
    };
    let command = arguments["command"].as_str().unwrap_or_default();
    let Some(parts) = (tool == "bash").then(|| split_command(command)).flatten() else {
        return vec![first];
    };
    let mut rules: Vec<String> = Vec::new();
    for part in parts.iter().filter(|part| needs_a_rule(part)) {
        let rule = format!("bash({} *)", command_prefix(part));
        if !rules.contains(&rule) {
            rules.push(rule);
        }
    }
    if rules.is_empty() {
        rules.push(first);
    }
    rules
}

fn needs_a_rule(part: &str) -> bool {
    part != "cd" && !part.starts_with("cd ") && !is_read_only(part)
}

fn single_rule(tool: &str, arguments: &Value, root: &Path) -> Option<String> {
    if tool == "bash"
        && (arguments["unsandboxed"].as_bool() == Some(true)
            || arguments["command"]
                .as_str()
                .is_none_or(|command| command.trim().is_empty()))
    {
        return None;
    }
    if writes_outside(tool, arguments, root) {
        return None;
    }
    let rule = Rule {
        tool: tool.into(),
        pattern: always_pattern(tool, arguments, root),
    };
    Some(show(&rule))
}

impl Permissions {
    /// Allows calls like this one from now on, after the user answered "always".
    pub(crate) fn allow_always(
        &mut self,
        tool: &str,
        arguments: &Value,
        root: &Path,
        source: Source,
    ) {
        for rule in always_rules(tool, arguments, root) {
            if let Some(rule) = parse(&rule) {
                self.ordered.push((Kind::Allow, rule, source));
            }
        }
    }

    /// The rules saved for this project with "always in this project".
    pub fn add_project_grants(&mut self, rules: &[String]) {
        let parsed = rules.iter().filter_map(|rule| parse(rule));
        self.ordered
            .extend(parsed.map(|rule| (Kind::Allow, rule, Source::Project)));
    }

    /// Every rule: `deny` first, then `allow` and `ask` in the order they are checked.
    pub fn listed(&self) -> Vec<Listed> {
        let built_in = default_deny();
        let denied = self.deny.iter().map(|rule| {
            let shown = show(rule);
            let source = if built_in.contains(&shown) {
                Source::BuiltIn
            } else {
                Source::Config
            };
            Listed {
                list: "deny",
                rule: shown,
                source,
            }
        });
        let ordered = self.ordered.iter().map(|(kind, rule, source)| Listed {
            list: match kind {
                Kind::Allow => "allow",
                Kind::Ask => "ask",
            },
            rule: show(rule),
            source: *source,
        });
        denied.chain(ordered).collect()
    }

    /// Takes back grant number `number` of `listed`, counted from 1; rules from the config stay.
    pub fn remove(&mut self, number: usize) -> Result<Listed, String> {
        let listed = self.listed();
        let found = number
            .checked_sub(1)
            .and_then(|index| listed.get(index))
            .ok_or_else(|| format!("no rule number {number}; /permissions lists them"))?;
        if !matches!(found.source, Source::Project | Source::Session) {
            return Err(format!(
                "{} comes from the {}; change it in config.toml",
                found.rule,
                found.source.name()
            ));
        }
        let index = number - 1 - self.deny.len();
        self.ordered.remove(index);
        Ok(found.clone())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::permissions::{Decision, Mode};

    const ROOT: &str = "/work/app";

    fn root() -> &'static Path {
        Path::new(ROOT)
    }

    #[test]
    fn always_names_the_command_prefix_the_file_or_the_host() {
        let rule = |tool: &str, arguments: Value| always_rule(tool, &arguments, root());
        assert_eq!(
            rule("bash", json!({"command": "npm run build -- --watch"})),
            Some("bash(npm run *)".into())
        );
        assert_eq!(
            rule("edit", json!({"path": "/work/app/src/main.rs"})),
            Some("edit(src/main.rs)".into())
        );
        assert_eq!(
            rule("web_fetch", json!({"url": "https://Docs.rs/x"})),
            Some("web_fetch(domain:docs.rs)".into())
        );
        assert_eq!(rule("web_search", json!({})), Some("web_search".into()));
        let unsandboxed = json!({"command": "make", "unsandboxed": true});
        assert_eq!(rule("bash", unsandboxed), None);
        assert_eq!(rule("bash", json!({"command": "  "})), None);
        assert_eq!(rule("write", json!({"path": "/etc/hosts"})), None);
    }

    #[test]
    fn always_on_a_compound_command_covers_each_part() {
        let command = json!({"command": "cd ~/app && python3 assets/build.py && ls -la"});
        assert_eq!(
            always_rule("bash", &command, root()),
            Some("bash(python3 *)".into())
        );
        let mut permissions = Permissions::new(Mode::Ask, &[], &[], &[]);
        permissions.allow_always("bash", &command, root(), Source::Session);
        assert_eq!(
            permissions.decide("bash", &command, root()),
            Decision::Allow
        );
        let other = json!({"command": "cd ~/app && rm -rf build"});
        assert_eq!(permissions.decide("bash", &other, root()), Decision::Ask);
    }

    #[test]
    fn an_edit_granted_always_covers_that_file_only() {
        let mut permissions = Permissions::new(Mode::Ask, &[], &[], &[]);
        let edit = |path: &str| json!({"path": path, "old": "a", "new": "b"});
        permissions.allow_always("edit", &edit("src/main.rs"), root(), Source::Session);
        let decide =
            |permissions: &Permissions, path: &str| permissions.decide("edit", &edit(path), root());
        assert_eq!(decide(&permissions, "src/main.rs"), Decision::Allow);
        assert_eq!(decide(&permissions, "src/lib.rs"), Decision::Ask);
    }

    #[test]
    fn lists_rules_by_source_and_removes_only_grants() {
        let mut permissions = Permissions::new(
            Mode::Ask,
            &["bash(cargo test*)".into()],
            &[],
            &[default_deny()[0].clone(), "bash(git push*)".into()],
        );
        permissions.add_project_grants(&["bash(npm run *)".into()]);
        let command = json!({"command": "make all"});
        permissions.allow_always("bash", &command, root(), Source::Session);
        let sources: Vec<_> = permissions
            .listed()
            .iter()
            .map(|listed| (listed.list, listed.source))
            .collect();
        assert_eq!(
            sources,
            [
                ("deny", Source::BuiltIn),
                ("deny", Source::Config),
                ("allow", Source::Config),
                ("allow", Source::Project),
                ("allow", Source::Session),
            ]
        );
        assert!(permissions.remove(3).is_err());
        assert!(permissions.remove(9).is_err());
        assert_eq!(
            permissions.remove(5).map(|listed| listed.rule),
            Ok("bash(make all *)".into())
        );
        assert_eq!(permissions.decide("bash", &command, root()), Decision::Ask);
        assert_eq!(
            permissions.remove(4).map(|listed| listed.source),
            Ok(Source::Project)
        );
        assert_eq!(permissions.listed().len(), 3);
    }
}
