//! Tools the model can call.

mod bash;
mod context;
mod edit;
mod files;
mod generated;
mod glob;
mod grep;
mod image;
mod jobs;
mod media;
mod output;
mod read;
mod sandbox;
mod skills;
mod spec;
mod undo;
mod video;
mod web;
mod write;

pub use context::{Limits, ToolContext};
pub use glob::project_files;
pub use image::{NAME as IMAGE_TOOL, spec as image_spec};
pub use jobs::Jobs;
pub use media::{Media, approval_note, is_media_tool};
pub use output::shorten;
pub use sandbox::{Sandbox, SandboxMode, blocked_reason};
pub use skills::{Kind as SkillKind, Scope, Skill, Skills};
pub use spec::specs;
pub use undo::{Checkpoints, Plan};
pub use video::NAME as VIDEO_TOOL;
pub use web::{Backend, SearchSettings, Web, WebSettings};

#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    pub text: String,
    pub is_error: bool,
    /// Images for the model, already saved as blobs.
    pub images: Vec<wick_wire::ContentBlock>,
}

impl ToolOutput {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
            images: Vec::new(),
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
            images: Vec::new(),
        }
    }
}

/// A path as the model and the user see it: with `/` on every system, so tool output and the
/// paths the model writes back look the same on Windows.
pub fn slashed(path: &std::path::Path) -> String {
    let text = path.display().to_string();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text
    }
}

const SECRET_SUFFIXES: &[&str] = &[
    "_API_KEY",
    "_ACCESS_KEY",
    "_TOKEN",
    "_SECRET",
    "_PASSWORD",
    "_CREDENTIALS",
];

/// Keeps wick's own keys away from the programs it starts: shell commands, MCP servers, hooks.
/// Variables set on `command` after this call still reach it.
pub fn remove_secrets(command: &mut std::process::Command) {
    for (name, _) in std::env::vars_os() {
        let upper = name.to_string_lossy().to_ascii_uppercase();
        if SECRET_SUFFIXES.iter().any(|suffix| upper.ends_with(suffix)) {
            command.env_remove(name);
        }
    }
}

pub fn run(name: &str, arguments: &serde_json::Value, context: &ToolContext) -> ToolOutput {
    match name {
        "read" => read::run(arguments, context),
        "write" => write::run(arguments, context),
        "edit" => edit::run(arguments, context),
        "bash" => bash::run(arguments, context),
        "bash_output" => jobs::run_output(arguments, context),
        "bash_kill" => jobs::run_kill(arguments, context),
        "grep" => grep::run(arguments, context),
        "glob" => glob::run(arguments, context),
        "skill" => skills::run(arguments, context),
        image::NAME => image::run(arguments, context),
        video::NAME => video::run(arguments, context),
        "web_fetch" => web::run_fetch(arguments, context),
        "web_search" => web::run_search(arguments, context),
        other => ToolOutput::error(format!(
            "unknown tool {other}; available: read, write, edit, bash, grep, glob, skill, \
             web_fetch, web_search"
        )),
    }
}

#[cfg(test)]
mod tests;
