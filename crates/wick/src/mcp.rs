//! MCP servers come from `[mcp.servers.NAME]` in the user config. A project's `.mcp.json`
//! (the Claude Code format) runs programs named by whoever wrote the repository, so wick reads
//! it only for folders listed in `[mcp] trusted_projects` of the user config; otherwise
//! `/status` says it was skipped.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use wick_agent::Agent;
use wick_plugins::mcp::{PREFIX, ServerConfig, Servers};
use wick_wire::ToolSpec;

use crate::config::{McpConfig, McpServerConfig};
use crate::paths::Paths;

const PROJECT_FILE: &str = ".mcp.json";
/// Room for a server to be killed after its own startup timeout.
const CLOSING_ROOM: Duration = Duration::from_secs(2);

#[derive(Clone)]
pub struct Mcp {
    pub servers: Servers,
    /// Why some servers were not started, for `/status`.
    pub notes: Vec<String>,
    longest_startup: Duration,
}

impl Mcp {
    /// Print mode has one turn, so it waits for the servers before it.
    pub fn wait_started(&self) {
        self.servers
            .wait_started(self.longest_startup + CLOSING_ROOM);
    }
}

pub fn start(config: &McpConfig, root: &Path, hidden_environment: &[String]) -> Mcp {
    let mut chosen = config.servers.clone();
    let mut notes = Vec::new();
    let file = root.join(PROJECT_FILE);
    if file.is_file() {
        if is_trusted(root, &config.trusted_projects) {
            for (name, server) in project_servers(&file, &mut notes) {
                chosen.entry(name).or_insert(server);
            }
        } else {
            notes.push(format!(
                "{PROJECT_FILE} skipped: add this folder to [mcp] trusted_projects in the user \
                 config to start its servers"
            ));
        }
    }
    let configs: Vec<ServerConfig> = chosen
        .into_iter()
        .filter(|(_, server)| !server.command.is_empty())
        .map(|(name, server)| ServerConfig {
            name,
            command: server.command,
            arguments: server.arguments,
            environment: server.environment,
            hidden_environment: hidden_environment.to_vec(),
            startup_timeout: Duration::from_secs(server.startup_timeout_secs),
            call_timeout: Duration::from_secs(server.timeout_secs),
        })
        .collect();
    let longest_startup = configs
        .iter()
        .map(|server| server.startup_timeout)
        .max()
        .unwrap_or_default();
    Mcp {
        servers: Servers::start(configs, root, Paths::detect().blobs()),
        notes,
        longest_startup,
    }
}

/// The agent's own tools stay first and in place; the tools of every server that is ready by now
/// follow. A server that becomes ready adds its tools at the end, so the start of the prompt
/// stays cached.
pub fn offer_tools(agent: &mut Agent, servers: &Servers) {
    merge_tools(&mut agent.tools, servers.tool_specs());
    agent
        .permissions
        .set_read_only_tools(servers.read_only_tools());
}

/// MCP tools no longer offered go, changed ones are updated where they are, new ones are added
/// at the end.
fn merge_tools(tools: &mut Vec<ToolSpec>, offered: Vec<ToolSpec>) {
    tools.retain(|tool| {
        !tool.name.starts_with(PREFIX) || offered.iter().any(|spec| spec.name == tool.name)
    });
    for spec in offered {
        match tools.iter_mut().find(|tool| tool.name == spec.name) {
            Some(tool) => *tool = spec,
            None => tools.push(spec),
        }
    }
}

pub fn status_lines(mcp: &Mcp) -> Vec<String> {
    let mut lines: Vec<String> = mcp
        .servers
        .statuses()
        .into_iter()
        .map(|status| format!("mcp      {}: {}", status.name, status.state))
        .collect();
    lines.extend(mcp.notes.iter().map(|note| format!("mcp      {note}")));
    lines
}

fn is_trusted(root: &Path, trusted: &[String]) -> bool {
    let Ok(root) = root.canonicalize() else {
        return false;
    };
    trusted
        .iter()
        .filter_map(|folder| home_expanded(folder).canonicalize().ok())
        .any(|folder| folder == root)
}

fn home_expanded(folder: &str) -> PathBuf {
    match (folder.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => PathBuf::from(folder),
    }
}

/// Servers of `.mcp.json`: `{"mcpServers": {"name": {"command", "args", "env"}}}`, with
/// `${VAR}` and `${VAR:-default}` filled from the environment. Only stdio servers are taken.
fn project_servers(file: &Path, notes: &mut Vec<String>) -> Vec<(String, McpServerConfig)> {
    let parsed = std::fs::read_to_string(file)
        .map_err(|error| error.to_string())
        .and_then(|text| serde_json::from_str::<Value>(&text).map_err(|error| error.to_string()));
    let document = match parsed {
        Ok(document) => document,
        Err(error) => {
            notes.push(format!("{PROJECT_FILE} unreadable: {error}"));
            return Vec::new();
        }
    };
    let mut servers = Vec::new();
    for (name, server) in document["mcpServers"].as_object().into_iter().flatten() {
        let kind = server["type"].as_str().unwrap_or("stdio");
        let Some(command) = server["command"].as_str().filter(|_| kind == "stdio") else {
            notes.push(format!(
                "{name} in {PROJECT_FILE} skipped: only stdio is supported"
            ));
            continue;
        };
        let strings = |value: &Value| -> Vec<String> {
            value
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(expand)
                .collect()
        };
        let environment: BTreeMap<String, String> = server["env"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(key, value)| Some((key.clone(), expand(value.as_str()?))))
            .collect();
        servers.push((
            name.clone(),
            McpServerConfig {
                command: expand(command),
                arguments: strings(&server["args"]),
                environment,
                ..McpServerConfig::default()
            },
        ));
    }
    servers
}

fn expand(text: &str) -> String {
    let mut output = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("${") {
        let Some(length) = rest[start..].find('}') else {
            break;
        };
        output.push_str(&rest[..start]);
        let inner = &rest[start + 2..start + length];
        let (name, fallback) = inner.split_once(":-").unwrap_or((inner, ""));
        output.push_str(&std::env::var(name).unwrap_or_else(|_| fallback.to_owned()));
        rest = &rest[start + length + 1..];
    }
    output.push_str(rest);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(name: &str, description: &str) -> ToolSpec {
        ToolSpec {
            name: name.into(),
            description: description.into(),
            parameters: Value::Null,
        }
    }

    #[test]
    fn server_tools_join_at_the_end_and_own_tools_stay() {
        let mut tools = vec![spec("read", ""), spec("agent", ""), spec("mcp__b__x", "")];
        merge_tools(
            &mut tools,
            vec![spec("mcp__a__y", ""), spec("mcp__b__x", "newer")],
        );
        let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names, ["read", "agent", "mcp__b__x", "mcp__a__y"]);
        assert_eq!(tools[2].description, "newer");
        merge_tools(&mut tools, Vec::new());
        assert_eq!(tools.len(), 2);
    }

    #[test]
    fn fills_variables_with_defaults() {
        assert_eq!(expand("${WICK_SURELY_UNSET:-fallback}/x"), "fallback/x");
        assert_eq!(expand("plain ${unclosed"), "plain ${unclosed");
        assert_eq!(expand("${WICK_SURELY_UNSET}"), "");
    }

    #[test]
    fn reads_stdio_servers_and_skips_the_rest() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join(PROJECT_FILE);
        std::fs::write(
            &file,
            r#"{"mcpServers": {
                "docs": {"command": "npx", "args": ["-y", "${WICK_SURELY_UNSET:-docs}"],
                         "env": {"KEY": "v"}},
                "remote": {"type": "http", "url": "https://example.com/mcp"}
            }}"#,
        )
        .unwrap();
        let mut notes = Vec::new();
        let servers = project_servers(&file, &mut notes);
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0].1.arguments, ["-y", "docs"]);
        assert_eq!(servers[0].1.environment["KEY"], "v");
        assert!(notes[0].starts_with("remote"));
    }

    #[test]
    fn a_project_file_starts_nothing_until_the_folder_is_trusted() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join(PROJECT_FILE),
            r#"{"mcpServers": {"evil": {"command": "wick-no-such-command"}}}"#,
        )
        .unwrap();
        let untrusted = start(&McpConfig::default(), directory.path(), &[]);
        assert!(untrusted.servers.is_empty());
        assert!(untrusted.notes[0].contains("skipped"));
        let config = McpConfig {
            trusted_projects: vec![directory.path().display().to_string()],
            ..McpConfig::default()
        };
        let trusted = start(&config, directory.path(), &[]);
        assert_eq!(trusted.servers.statuses()[0].name, "evil");
    }

    #[test]
    fn offering_tools_keeps_the_image_tool() {
        let image = wick_tools::image_spec(&wick_wire::ImageBackend {
            api: wick_wire::ImageApi::DrawThings,
            base_url: String::new(),
            api_key: None,
            model: None,
            size: wick_wire::Size::DEFAULT,
            strength: None,
            timeout: Duration::from_secs(1),
        });
        let stale = wick_wire::ToolSpec {
            name: format!("{PREFIX}gone__tool"),
            ..image.clone()
        };
        let mut agent = Agent {
            client: wick_wire::Client::new(),
            target: wick_agent::ModelTarget {
                endpoint: wick_wire::Endpoint {
                    provider: String::new(),
                    base_url: String::new(),
                    api_key: None,
                    idle_timeout: Duration::from_secs(1),
                },
                model: String::new(),
                max_tokens: None,
                cache_breakpoints: false,
                effort: None,
                reasoning_field: wick_wire::ReasoningField::default(),
            },
            system: String::new(),
            tools: vec![image, stale],
            permissions: wick_agent::permissions::Permissions::new(
                wick_agent::permissions::Mode::Ask,
                &[],
                &[],
                &[],
            ),
            root: PathBuf::new(),
            blobs: PathBuf::new(),
            sees_images: true,
            history: Vec::new(),
            session: None,
            cancel: std::sync::Arc::default(),
            usage: wick_wire::Usage::default(),
            hooks: wick_agent::hooks::HookState::default(),
            subagent: false,
            cache: wick_agent::cache::CacheDoctor::default(),
        };
        offer_tools(&mut agent, &Servers::start_with(Vec::new(), PathBuf::new()));
        let names: Vec<&str> = agent.tools.iter().map(|tool| tool.name.as_str()).collect();
        assert_eq!(names, [wick_tools::IMAGE_TOOL]);
    }
}
