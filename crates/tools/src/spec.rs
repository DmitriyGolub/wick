use serde_json::{Value, json};
use wick_wire::ToolSpec;

const BASH: &str = "Run a shell command in the project; returns the output tail. A sandbox \
may block writes outside the project and temp folders, and the network: if it blocked a needed \
command, retry with `unsandboxed` (the user is asked). Servers and watchers: \
`run_in_background` returns a job id. Still running after `wait` seconds (default 120), it \
goes on as a job; `timeout` kills it instead.";

/// A tool whose arguments are one object with `properties`, of which `required` must be given.
/// Every word here is sent with every request, so the schema carries no defaults: no
/// `additionalProperties`, and no `required` when nothing is.
pub(crate) fn tool(
    name: &str,
    description: &str,
    properties: &Value,
    required: &[&str],
) -> ToolSpec {
    let mut parameters = json!({"type": "object", "properties": properties});
    if !required.is_empty() {
        parameters["required"] = json!(required);
    }
    ToolSpec {
        name: name.into(),
        description: description.into(),
        parameters,
    }
}

fn bash_tool() -> ToolSpec {
    tool(
        "bash",
        BASH,
        &json!({
            "command": {"type": "string"},
            "wait": {"type": "integer", "minimum": 0},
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
            "Read a text file, image or folder, or several with `paths`. Lines are numbered from 1.",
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
        tool(
            "bash_output",
            "New output of a background job and whether it still runs. With `wait` (seconds) it \
first waits until the job ends or, with `until`, prints that text; use it instead of sleep.",
            &json!({
                "id": {"type": "string"},
                "wait": {"type": "integer", "minimum": 0},
                "until": {"type": "string"},
            }),
            &["id"],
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
            let required = spec.parameters["required"].as_array();
            for required in required.into_iter().flatten() {
                assert!(
                    properties.contains_key(required.as_str().unwrap()),
                    "{}",
                    spec.name
                );
            }
        }
    }
}
