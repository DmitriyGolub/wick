//! Tools the model can call.

mod bash;
mod context;
mod edit;
mod files;
mod glob;
mod grep;
mod output;
mod read;
mod sandbox;
mod skills;
mod spec;
mod undo;
mod write;

pub use context::{Limits, ToolContext};
pub use output::shorten;
pub use sandbox::{Sandbox, SandboxMode};
pub use skills::{Scope, Skill, Skills};
pub use spec::specs;
pub use undo::{Checkpoints, Plan};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    pub text: String,
    pub is_error: bool,
}

impl ToolOutput {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
        }
    }
}

pub fn run(name: &str, arguments: &serde_json::Value, context: &ToolContext) -> ToolOutput {
    match name {
        "read" => read::run(arguments, context),
        "write" => write::run(arguments, context),
        "edit" => edit::run(arguments, context),
        "bash" => bash::run(arguments, context),
        "grep" => grep::run(arguments, context),
        "glob" => glob::run(arguments, context),
        "skill" => skills::run(arguments, context),
        other => ToolOutput::error(format!(
            "unknown tool {other}; available: read, write, edit, bash, grep, glob, skill"
        )),
    }
}

#[cfg(test)]
mod tests;
