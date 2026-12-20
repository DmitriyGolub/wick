use serde_json::{Value, json};
use wick_wire::ToolSpec;

const BASH: &str = "Run a shell command in the project. Returns the tail of the output. \
Commands may run in a sandbox that allows writes only in the project and temporary folders and \
cuts the network. Set `unsandboxed` only after the sandbox blocked a command that needs more; \
the user is asked first. Servers and watchers go with `run_in_background`: the call returns \
a job id at once.";

/// A tool whose arguments are one object with `properties`, of which `required` must be given.
pub(crate) fn tool(
    name: &str,
    description: &str,
    properties: &Value,
    required: &[&str],
) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        parameters: json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false,
        }),
    }
}

fn bash_tool() -> ToolSpec {
    tool(
        "bash",
        BASH,
        &json!({
            "command": {"type": "string"},
            "timeout": {"type": "integer", "minimum": 1},
            "cwd": {"type": "string"},
            "unsandboxed": {"type": "boolean"},
            "run_in_background": {"type": "boolean"},
        }),
        &["command"],
    )
}

fn job_tool(name: &str, description: &str) -> ToolSpec {
    tool(
        name,
        description,
        &json!({"id": {"type": "string"}}),
        &["id"],
    )
}

/// The core tools, in the fixed order that keeps the prompt prefix stable.
pub fn specs() -> Vec<ToolSpec> {
    vec![
        tool(
            "read",
            "Read a text file, or several at once with `paths`. Lines are numbered from 1.",
            &json!({
                "path": {"type": "string"},
                "paths": {"type": "array", "items": {"type": "string"}},
                "offset": {"type": "integer", "minimum": 1},
                "limit": {"type": "integer", "minimum": 1},
            }),
            &[],
        ),
        tool(
            "write",
            "Create or overwrite a file with the full content.",
            &json!({"path": {"type": "string"}, "content": {"type": "string"}}),
            &["path", "content"],
        ),
        tool(
            "edit",
            "Replace an exact, unique piece of text in a file.",
            &json!({
                "path": {"type": "string"},
                "old": {"type": "string"},
                "new": {"type": "string"},
                "all": {"type": "boolean"},
            }),
            &["path", "old", "new"],
        ),
        bash_tool(),
        job_tool(
            "bash_output",
            "New output of a background job, and whether it still runs.",
        ),
        job_tool("bash_kill", "Stop a background job."),
        tool(
            "grep",
            "Search file contents with a regular expression.",
            &json!({
                "pattern": {"type": "string"},
                "path": {"type": "string"},
                "glob": {"type": "string"},
                "ignore_case": {"type": "boolean"},
            }),
            &["pattern"],
        ),
        tool(
            "glob",
            "Find files by glob pattern, newest first.",
            &json!({"pattern": {"type": "string"}, "path": {"type": "string"}}),
            &["pattern"],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn six_tools_with_required_fields_declared() {
        let specs = specs();
        let names: Vec<_> = specs.iter().map(|spec| spec.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "read",
                "write",
                "edit",
                "bash",
                "bash_output",
                "bash_kill",
                "grep",
                "glob"
            ]
        );
        for spec in &specs {
            let properties = spec.parameters["properties"].as_object().unwrap();
            for required in spec.parameters["required"].as_array().unwrap() {
                assert!(
                    properties.contains_key(required.as_str().unwrap()),
                    "{}",
                    spec.name
                );
            }
        }
    }
}
