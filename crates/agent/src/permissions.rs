//! Rules `tool(pattern)` with allow, ask and deny lists plus a mode.

mod glob;

use std::path::Path;

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Plan,
    Ask,
    AutoEdit,
    Yolo,
}

impl Mode {
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "plan" => Some(Self::Plan),
            "ask" => Some(Self::Ask),
            "auto-edit" => Some(Self::AutoEdit),
            "yolo" => Some(Self::Yolo),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    Ask,
    Deny(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Rule {
    tool: String,
    pattern: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Allow,
    Ask,
}

#[derive(Debug, Clone)]
pub struct Permissions {
    pub mode: Mode,
    deny: Vec<Rule>,
    ordered: Vec<(Kind, Rule)>,
}

const READ_ONLY_COMMANDS: &[&str] = &[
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
];

pub const DEFAULT_DENY: &[&str] = &[
    "read(**/.env*)",
    "read(**/*.pem)",
    "read(**/id_*)",
    "read(**/*.key)",
];

impl Permissions {
    pub fn new(mode: Mode, allow: &[String], ask: &[String], deny: &[String]) -> Self {
        let parse_all = |rules: &[String]| {
            rules
                .iter()
                .filter_map(|rule| parse(rule))
                .collect::<Vec<_>>()
        };
        let mut ordered: Vec<(Kind, Rule)> = parse_all(allow)
            .into_iter()
            .map(|rule| (Kind::Allow, rule))
            .collect();
        ordered.extend(parse_all(ask).into_iter().map(|rule| (Kind::Ask, rule)));
        Self {
            mode,
            deny: parse_all(deny),
            ordered,
        }
    }

    /// Adds `tool(prefix*)` for the rest of the session after the user answered "always".
    pub fn allow_always(&mut self, tool: &str, arguments: &Value) {
        let pattern = always_pattern(tool, arguments);
        self.ordered.push((
            Kind::Allow,
            Rule {
                tool: tool.into(),
                pattern,
            },
        ));
    }

    pub fn decide(&self, tool: &str, arguments: &Value, root: &Path) -> Decision {
        if let Some(paths) = arguments["paths"].as_array() {
            return self.decide_each_path(tool, paths, root);
        }
        let target = target(tool, arguments, root);
        if let Some(rule) = self.deny.iter().find(|rule| matches(rule, tool, &target)) {
            return Decision::Deny(format!("blocked by rule {}", show(rule)));
        }
        if writes_outside(tool, arguments, root) {
            return Decision::Ask;
        }
        if tool == "bash" {
            return self.decide_command(&target);
        }
        if let Some(kind) = self.last_match(tool, &target) {
            return decision(kind);
        }
        self.by_mode(tool)
    }

    /// A call over several files is as strict as its strictest file.
    fn decide_each_path(&self, tool: &str, paths: &[Value], root: &Path) -> Decision {
        let mut result = Decision::Allow;
        for path in paths {
            let single = serde_json::json!({ "path": path.as_str().unwrap_or(".") });
            match self.decide(tool, &single, root) {
                Decision::Deny(reason) => return Decision::Deny(reason),
                Decision::Ask => result = Decision::Ask,
                Decision::Allow => {}
            }
        }
        result
    }

    fn decide_command(&self, command: &str) -> Decision {
        let Some(parts) = split_command(command) else {
            return if self.mode == Mode::Yolo {
                Decision::Allow
            } else {
                Decision::Ask
            };
        };
        let mut result = Decision::Allow;
        for part in parts {
            if let Some(rule) = self.deny.iter().find(|rule| matches(rule, "bash", &part)) {
                return Decision::Deny(format!("blocked by rule {}", show(rule)));
            }
            let part_decision = match self.last_match("bash", &part) {
                Some(kind) => decision(kind),
                None if self.mode == Mode::Plan => {
                    return Decision::Deny("plan mode: no commands".into());
                }
                None if self.mode == Mode::Yolo || is_read_only(&part) => Decision::Allow,
                None => Decision::Ask,
            };
            if part_decision == Decision::Ask {
                result = Decision::Ask;
            }
        }
        result
    }

    fn last_match(&self, tool: &str, target: &str) -> Option<Kind> {
        self.ordered
            .iter()
            .rev()
            .find(|(_, rule)| matches(rule, tool, target))
            .map(|(kind, _)| *kind)
    }

    fn by_mode(&self, tool: &str) -> Decision {
        let reads = matches!(tool, "read" | "grep" | "glob");
        let edits = matches!(tool, "edit" | "write");
        match self.mode {
            _ if reads => Decision::Allow,
            Mode::Plan if edits => Decision::Deny("plan mode: no changes".into()),
            Mode::AutoEdit if edits => Decision::Allow,
            Mode::Yolo => Decision::Allow,
            _ => Decision::Ask,
        }
    }
}

fn decision(kind: Kind) -> Decision {
    match kind {
        Kind::Allow => Decision::Allow,
        Kind::Ask => Decision::Ask,
    }
}

fn parse(rule: &str) -> Option<Rule> {
    let rule = rule.trim();
    match rule.split_once('(') {
        Some((tool, rest)) => Some(Rule {
            tool: tool.trim().into(),
            pattern: Some(rest.strip_suffix(')')?.into()),
        }),
        None if !rule.is_empty() => Some(Rule {
            tool: rule.into(),
            pattern: None,
        }),
        None => None,
    }
}

fn show(rule: &Rule) -> String {
    rule.pattern.as_ref().map_or_else(
        || rule.tool.clone(),
        |pattern| format!("{}({pattern})", rule.tool),
    )
}

fn matches(rule: &Rule, tool: &str, target: &str) -> bool {
    if rule.tool != tool {
        return false;
    }
    let Some(pattern) = &rule.pattern else {
        return true;
    };
    if tool == "bash" {
        return match pattern.strip_suffix('*') {
            Some(prefix) => target.starts_with(prefix.trim_end()),
            None => target == pattern,
        };
    }
    glob::matches(pattern, target)
}

/// What a rule pattern is compared with: the command, or the path relative to the project.
fn target(tool: &str, arguments: &Value, root: &Path) -> String {
    let key = match tool {
        "bash" => {
            return arguments["command"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_owned();
        }
        _ => "path",
    };
    let raw = arguments[key].as_str().unwrap_or(".");
    let path = Path::new(raw);
    let relative = if path.is_absolute() {
        path.strip_prefix(root).unwrap_or(path)
    } else {
        path
    };
    relative.to_string_lossy().replace('\\', "/")
}

fn writes_outside(tool: &str, arguments: &Value, root: &Path) -> bool {
    if !matches!(tool, "write" | "edit") {
        return false;
    }
    let raw = arguments["path"].as_str().unwrap_or_default();
    let path = Path::new(raw);
    let escapes = path
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir));
    (path.is_absolute() && !path.starts_with(root)) || escapes
}

/// Splits `a && b | c` into simple commands. `None` when the command can't be judged by parts.
pub fn split_command(command: &str) -> Option<Vec<String>> {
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

fn is_read_only(command: &str) -> bool {
    READ_ONLY_COMMANDS
        .iter()
        .any(|safe| command == *safe || command.starts_with(&format!("{safe} ")))
        || (command.starts_with("find ")
            && !command.contains("-exec")
            && !command.contains("-delete"))
}

fn always_pattern(tool: &str, arguments: &Value) -> Option<String> {
    if tool != "bash" {
        return None;
    }
    let command = arguments["command"].as_str().unwrap_or_default();
    let words: Vec<&str> = command.split_whitespace().take(2).collect();
    Some(format!("{}*", words.join(" ")))
}

#[cfg(test)]
mod tests;
