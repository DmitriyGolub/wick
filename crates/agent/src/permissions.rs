//! Rules `tool(pattern)` with allow, ask and deny lists plus a mode.

mod browser;
mod command;
mod directories;
mod glob;
mod grants;
mod lists;
mod mcp;
mod outside;
mod rule;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

pub use browser::without_private_fields;
pub(crate) use command::is_secret_path;
pub use command::shell_words;
use command::{is_read_only, split_command};
pub use grants::{Listed, Source, always_rule, always_rules};
pub use lists::{Addition, Additions, CommandLists, Entry, ListedCommands, configure, lists};
pub use outside::CRASHED_IN_SANDBOX;
use rule::{Rule, matches, parse, show, target, writes_outside};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Plan,
    Ask,
    AutoEdit,
    Yolo,
}

/// The simple commands of a shell line, split at `|`, `;` and `&` outside quotes, without the
/// redirections that only hide output; `None` when the line can't be split safely.
pub fn command_parts(command: &str) -> Option<Vec<String>> {
    split_command(command)
}

/// A shell command made only of commands that read, with `cd` between them allowed: what the
/// interface groups as looking around rather than shows as work.
pub fn command_reads_only(command: &str) -> bool {
    split_command(command).is_some_and(|parts| {
        parts
            .iter()
            .all(|part| part == "cd" || part.starts_with("cd ") || is_read_only(part))
    })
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Allow,
    Ask,
}

#[derive(Debug, Clone)]
pub struct Permissions {
    pub mode: Mode,
    deny: Vec<Rule>,
    ordered: Vec<(Kind, Rule, Source)>,
    /// MCP tools whose server says they only read.
    read_only: BTreeSet<String>,
    /// `allowed-tools` of every skill by name, and the rules of the skills active this turn.
    skill_rules: BTreeMap<String, Vec<Rule>>,
    active_skills: Vec<Rule>,
    /// Folders added with `/add-dir`: writes there count as inside the project.
    added: Vec<std::path::PathBuf>,
    /// Programs that crashed inside the sandbox in this session.
    crashed_in_sandbox: BTreeSet<String>,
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
/// The built-in `deny` rules: `read` of the secret file names in `defaults.toml`.
pub fn default_deny() -> Vec<String> {
    lists().secret_rules()
}

impl Permissions {
    pub fn new(mode: Mode, allow: &[String], ask: &[String], deny: &[String]) -> Self {
        let parse_all = |rules: &[String]| {
            rules
                .iter()
                .filter_map(|rule| parse(rule))
                .collect::<Vec<_>>()
        };
        let mut ordered: Vec<(Kind, Rule, Source)> = parse_all(allow)
            .into_iter()
            .map(|rule| (Kind::Allow, rule, Source::Config))
            .collect();
        ordered.extend(
            parse_all(ask)
                .into_iter()
                .map(|rule| (Kind::Ask, rule, Source::Config)),
        );
        Self {
            mode,
            deny: parse_all(deny),
            ordered,
            read_only: BTreeSet::new(),
            skill_rules: BTreeMap::new(),
            active_skills: Vec::new(),
            added: Vec::new(),
            crashed_in_sandbox: BTreeSet::new(),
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

    pub(crate) fn end_skills(&mut self) {
        self.active_skills.clear();
    }

    fn skill_allows(&self, tool: &str, target: &str) -> bool {
        self.active_skills
            .iter()
            .any(|rule| matches(rule, tool, target))
    }

    pub fn set_read_only_tools(&mut self, tools: impl IntoIterator<Item = String>) {
        self.read_only = tools.into_iter().collect();
    }

    /// A call that only reads: it may run next to others and before the reply ends.
    pub(crate) fn reads_only(&self, tool: &str, arguments: &Value) -> bool {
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
        if writes_outside(tool, arguments, root)
            && !self.writes_inside_added(arguments)
            && self.mode != Mode::Yolo
        {
            return Decision::Ask;
        }
        if tool == browser::NAME {
            return self.decide_browser(arguments, &target);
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

    /// A command that leaves the sandbox asks even when `allow` rules match, like a write outside
    /// the project; only `yolo` runs it without a question.
    fn without_sandbox(&self, decision: Decision) -> Decision {
        match decision {
            Decision::Deny(reason) => Decision::Deny(reason),
            _ if self.mode == Mode::Plan => Decision::Deny(PLAN_SANDBOX.into()),
            _ if self.mode == Mode::Yolo => Decision::Allow,
            _ => Decision::Ask,
        }
    }

    fn last_match(&self, tool: &str, target: &str) -> Option<Kind> {
        self.ordered
            .iter()
            .rev()
            .find(|(_, rule, _)| matches(rule, tool, target))
            .map(|(kind, _, _)| *kind)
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
            "read" | "grep" | "glob" | "agent" | "skill" | "bash_output" | "bash_kill" | "plan"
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

#[cfg(test)]
mod tests;
