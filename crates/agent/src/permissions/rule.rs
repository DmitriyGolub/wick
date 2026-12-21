//! One rule `tool(pattern)` and what a call is compared with.

use std::path::Path;

use serde_json::Value;

use super::{glob, mcp};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rule {
    pub(super) tool: String,
    pub(super) pattern: Option<String>,
}

pub(super) fn parse(rule: &str) -> Option<Rule> {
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

pub(super) fn show(rule: &Rule) -> String {
    rule.pattern.as_ref().map_or_else(
        || rule.tool.clone(),
        |pattern| format!("{}({pattern})", rule.tool),
    )
}

pub(super) fn matches(rule: &Rule, tool: &str, target: &str) -> bool {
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
pub(super) fn target(tool: &str, arguments: &Value, root: &Path) -> String {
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
        super::browser::NAME => return super::browser::domain(arguments),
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

pub(super) fn writes_outside(tool: &str, arguments: &Value, root: &Path) -> bool {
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

/// "Always" covers a command by its first two words, a fetch by its host, an edit or a write
/// by its file, and any other tool as a whole.
pub(super) fn always_pattern(tool: &str, arguments: &Value, root: &Path) -> Option<String> {
    match tool {
        "web_fetch" => {
            let host = url_host(arguments["url"].as_str().unwrap_or_default());
            Some(format!("domain:{host}"))
        }
        super::browser::NAME => {
            let domain = super::browser::domain(arguments);
            (!domain.is_empty()).then(|| format!("domain:{domain}"))
        }
        "edit" | "write" => Some(target(tool, arguments, root)),
        "bash" => Some(format!(
            "{} *",
            command_prefix(arguments["command"].as_str().unwrap_or_default())
        )),
        _ => None,
    }
}

/// The program and its subcommand, as "always" keeps them: `npm run`, `git push`, but `pandoc`
/// alone for `pandoc /tmp/a.html`, since a path or a flag is not a subcommand.
pub(super) fn command_prefix(command: &str) -> String {
    let mut words = command.split_whitespace();
    let program = words.next().unwrap_or_default();
    match words.next() {
        Some(word) if is_subcommand(word) => format!("{program} {word}"),
        _ => program.to_owned(),
    }
}

pub(super) fn is_subcommand(word: &str) -> bool {
    word.chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic())
        && word.chars().all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | ':')
        })
}
