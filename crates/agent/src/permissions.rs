//! Rules `tool(pattern)` with allow, ask and deny lists plus a mode.

mod glob;
mod mcp;

use std::collections::{BTreeMap, BTreeSet};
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

    pub fn name(self) -> &'static str {
        match self {
            Self::Plan => "plan",
            Self::Ask => "ask",
            Self::AutoEdit => "auto-edit",
            Self::Yolo => "yolo",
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
    /// MCP tools whose server says they only read.
    read_only: BTreeSet<String>,
    /// `allowed-tools` of every skill by name, and the rules of the skills active this turn.
    skill_rules: BTreeMap<String, Vec<Rule>>,
    active_skills: Vec<Rule>,
}

/// Notes wick adds before a prompt; they start with `[wick: ` and are not shown as prompts.
pub const PLAN_ON: &str = "[wick: plan mode is on. Do not change anything: edits, writes and \
commands that change state are refused. Read files and run read-only commands to learn what you \
need, then answer with a plan: the steps in order, the files and functions each step touches, \
how to check the result, and open questions or risks.]";

pub const PLAN_OFF: &str = "[wick: plan mode is off. You may change files and run commands again \
as the permission mode allows.]";

pub fn is_wick_note(text: &str) -> bool {
    text.starts_with("[wick: ")
}

const PLAN_COMMANDS: &str = "plan mode: only read-only commands such as ls, cat, grep, git log; describe the rest in the plan";
const PLAN_SANDBOX: &str = "plan mode: commands run only inside the sandbox";
/// Redirects that only hide or merge error output, so they do not make a command unsafe.
const HARMLESS_REDIRECTS: &[&str] = &["2>/dev/null", "2>&1"];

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

pub const DEFAULT_DENY: &[&str] = &[
    "read(**/.env*)",
    "read(**/*.pem)",
    "read(**/id_*)",
    "read(**/*.key)",
    "read(**/auth.json)",
    "read(**/.credentials.json)",
    "read(**/.netrc)",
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
            read_only: BTreeSet::new(),
            skill_rules: BTreeMap::new(),
            active_skills: Vec::new(),
        }
    }

    /// The `allowed-tools` rules of each skill, used once the skill is started.
    pub fn set_skill_rules(&mut self, skills: impl IntoIterator<Item = (String, Vec<String>)>) {
        self.skill_rules = skills
            .into_iter()
            .map(|(name, rules)| (name, rules.iter().filter_map(|rule| parse(rule)).collect()))
            .collect();
    }

    /// Until the turn ends, calls the skill's `allowed-tools` match run without a question. They
    /// only stand in for a question the mode would ask: denials, plan mode, writes outside the
    /// project and commands without the sandbox stay as they are.
    pub fn activate_skill(&mut self, name: &str) {
        if let Some(rules) = self.skill_rules.get(name) {
            self.active_skills.extend(rules.iter().cloned());
        }
    }

    pub fn end_skills(&mut self) {
        self.active_skills.clear();
    }

    fn skill_allows(&self, tool: &str, target: &str) -> bool {
        self.active_skills
            .iter()
            .any(|rule| matches(rule, tool, target))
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

    pub fn set_read_only_tools(&mut self, tools: impl IntoIterator<Item = String>) {
        self.read_only = tools.into_iter().collect();
    }

    /// A call that only reads: it may run next to others and before the reply ends.
    pub fn reads_only(&self, tool: &str, arguments: &Value) -> bool {
        match tool {
            "read" | "grep" | "glob" | "bash_output" => true,
            "bash" => {
                arguments["unsandboxed"].as_bool() != Some(true)
                    && arguments["run_in_background"].as_bool() != Some(true)
                    && arguments["command"]
                        .as_str()
                        .and_then(split_command)
                        .is_some_and(|parts| parts.iter().all(|part| is_read_only(part)))
            }
            _ => mcp::is_mcp(tool) && self.read_only.contains(tool),
        }
    }

    pub fn decide(&self, tool: &str, arguments: &Value, root: &Path) -> Decision {
        if let Some(paths) = arguments["paths"].as_array()
            && !mcp::is_mcp(tool)
        {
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
            let decision = self.decide_command(&target);
            return if arguments["unsandboxed"].as_bool() == Some(true) {
                self.without_sandbox(decision)
            } else {
                decision
            };
        }
        if let Some(kind) = self.last_match(tool, &target) {
            return decision(kind);
        }
        match self.by_mode(tool) {
            Decision::Ask if self.skill_allows(tool, &target) => Decision::Allow,
            other => other,
        }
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
            return match self.mode {
                Mode::Yolo => Decision::Allow,
                Mode::Plan => Decision::Deny(PLAN_COMMANDS.into()),
                _ => Decision::Ask,
            };
        };
        let mut result = Decision::Allow;
        for part in parts {
            if let Some(rule) = self.deny.iter().find(|rule| matches(rule, "bash", &part)) {
                return Decision::Deny(format!("blocked by rule {}", show(rule)));
            }
            let part_decision = match self.last_match("bash", &part) {
                Some(kind) => decision(kind),
                None if self.mode == Mode::Yolo || is_read_only(&part) => Decision::Allow,
                None if self.mode == Mode::Plan => return Decision::Deny(PLAN_COMMANDS.into()),
                None if self.skill_allows("bash", &part) => Decision::Allow,
                None => Decision::Ask,
            };
            if part_decision == Decision::Ask {
                result = Decision::Ask;
            }
        }
        result
    }

    /// A command that leaves the sandbox always asks, `yolo` and `allow` rules included, like a
    /// write outside the project.
    fn without_sandbox(&self, decision: Decision) -> Decision {
        match decision {
            Decision::Deny(reason) => Decision::Deny(reason),
            _ if self.mode == Mode::Plan => Decision::Deny(PLAN_SANDBOX.into()),
            _ => Decision::Ask,
        }
    }

    fn last_match(&self, tool: &str, target: &str) -> Option<Kind> {
        self.ordered
            .iter()
            .rev()
            .find(|(_, rule)| matches(rule, tool, target))
            .map(|(kind, _)| *kind)
    }

    /// Web calls are network reads that can carry data out in a URL or a query, so they ask in
    /// every mode but `yolo`, plan mode included, like Claude Code's `WebFetch`; "always" then
    /// covers the host of a fetch, or `web_search` as a whole.
    fn by_mode(&self, tool: &str) -> Decision {
        if mcp::is_mcp(tool) {
            return mcp::by_mode(tool, self.mode, self.read_only.contains(tool));
        }
        let reads = matches!(
            tool,
            "read" | "grep" | "glob" | "agent" | "skill" | "bash_output" | "bash_kill"
        );
        let network = matches!(tool, "web_fetch" | "web_search");
        let edits = matches!(tool, "edit" | "write" | "image_generate" | "video_generate");
        match self.mode {
            _ if reads => Decision::Allow,
            Mode::Plan if edits => Decision::Deny("plan mode: no changes".into()),
            _ if network && self.mode != Mode::Yolo => Decision::Ask,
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
            tool: mcp::normalize(tool.trim()),
            pattern: Some(rest.strip_suffix(')')?.into()),
        }),
        None if !rule.is_empty() => Some(Rule {
            tool: mcp::normalize(rule),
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
    if !mcp::names_match(&rule.tool, tool) {
        return false;
    }
    let Some(pattern) = &rule.pattern else {
        return true;
    };
    if mcp::is_mcp(tool) {
        return mcp::wildcard(pattern, target);
    }
    if tool == "bash" {
        return match pattern.strip_suffix('*') {
            Some(prefix) => target.starts_with(prefix.trim_end()),
            None => target == pattern,
        };
    }
    if let Some(domain) = pattern.strip_prefix("domain:") {
        return matches_domain(&domain.to_ascii_lowercase(), target);
    }
    glob::matches(pattern, target)
}

/// `domain:example.com` is that host only; `domain:*.example.com` is every subdomain and the
/// domain itself.
fn matches_domain(domain: &str, host: &str) -> bool {
    match domain.strip_prefix("*.") {
        Some(parent) => host == parent || host.ends_with(&format!(".{parent}")),
        None => host == domain,
    }
}

/// The host of a URL in lowercase, without user, port or path: what `domain:` rules see.
fn url_host(url: &str) -> String {
    let after_scheme = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = if host.starts_with('[') {
        host.split(']')
            .next()
            .unwrap_or(host)
            .trim_start_matches('[')
    } else {
        host.split(':').next().unwrap_or(host)
    };
    host.to_ascii_lowercase()
}

/// What a rule pattern is compared with: the command, the host of a URL, the search query, or
/// the path relative to the project.
fn target(tool: &str, arguments: &Value, root: &Path) -> String {
    let key = match tool {
        "bash" => {
            return arguments["command"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .to_owned();
        }
        _ if mcp::is_mcp(tool) => return mcp::target(arguments),
        "web_fetch" => return url_host(arguments["url"].as_str().unwrap_or_default()),
        "web_search" => return arguments["query"].as_str().unwrap_or_default().to_owned(),
        _ => "path",
    };
    let raw = arguments[key].as_str().unwrap_or(".");
    let path = Path::new(raw);
    let relative = if is_rooted(path) {
        path.strip_prefix(root).unwrap_or(path)
    } else {
        path
    };
    relative.to_string_lossy().replace('\\', "/")
}

fn writes_outside(tool: &str, arguments: &Value, root: &Path) -> bool {
    if !matches!(tool, "write" | "edit" | "image_generate" | "video_generate") {
        return false;
    }
    let raw = arguments["path"].as_str().unwrap_or_default();
    let path = Path::new(raw);
    let escapes = path
        .components()
        .any(|part| matches!(part, std::path::Component::ParentDir));
    (is_rooted(path) && !path.starts_with(root)) || escapes
}

/// A path that does not hang off the project: absolute, and on Windows also `\x` (the current
/// drive) and `C:x` (another drive's working folder).
fn is_rooted(path: &Path) -> bool {
    path.has_root()
        || matches!(
            path.components().next(),
            Some(std::path::Component::Prefix(_))
        )
}

/// Splits `a && b | c` into simple commands. `None` when the command can't be judged by parts.
pub fn split_command(command: &str) -> Option<Vec<String>> {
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
fn is_read_only(command: &str) -> bool {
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

/// "Always" covers a command by its first two words, a fetch by its host, and any other tool
/// as a whole.
fn always_pattern(tool: &str, arguments: &Value) -> Option<String> {
    if tool == "web_fetch" {
        let host = url_host(arguments["url"].as_str().unwrap_or_default());
        return Some(format!("domain:{host}"));
    }
    if tool != "bash" {
        return None;
    }
    let command = arguments["command"].as_str().unwrap_or_default();
    let words: Vec<&str> = command.split_whitespace().take(2).collect();
    Some(format!("{}*", words.join(" ")))
}

#[cfg(test)]
mod tests;
