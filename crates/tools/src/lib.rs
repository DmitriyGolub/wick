//! Tools the model can call.

mod bash;
pub mod browser;
mod checker;
mod context;
mod edit;
mod files;
mod generated;
mod glob;
mod grep;
mod image;
mod imports;
mod jobs;
mod login_path;
mod media;
mod missing;
mod output;
mod plan;
mod process;
mod read;
mod sandbox;
mod skills;
mod spec;
mod undo;
mod video;
mod web;
mod write;

pub use context::ToolContext;
pub use edit::edited_text;
pub use glob::project_files;
pub use image::{NAME as IMAGE_TOOL, spec as image_spec};
pub use jobs::{JobView, Jobs};
pub use login_path::{find_login_path, use_login_path};
pub use media::{Media, approval_note, is_media_tool};
pub use output::shorten;
pub use plan::{
    Item as PlanItem, NAME as PLAN_TOOL, Status as PlanStatus, current as plan_current,
    progress as plan_progress, spec as plan_spec,
};
pub use process::{kill_group, remove_secrets, shell, stop_all};
pub use sandbox::{
    CRASHED_IN_SANDBOX, Sandbox, SandboxMode, blocked_reason, probe as probe_sandbox,
};
pub use skills::{Kind as SkillKind, Scope, Skill, Skills};
pub use spec::specs;
pub use undo::{Checkpoints, TurnMark, Undone};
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
        plan::NAME => plan::run(arguments, context),
        image::NAME => image::run(arguments, context),
        video::NAME => video::run(arguments, context),
        "web_fetch" => web::run_fetch(arguments, context),
        "web_search" => web::run_search(arguments, context),
        browser::NAME => browser::run(arguments, context),
        other => ToolOutput::error(format!(
            "unknown tool {other}; available: read, write, edit, bash, grep, glob, skill, \
             web_fetch, web_search"
        )),
    }
}

#[cfg(test)]
mod tests;
