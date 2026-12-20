//! `cargo xtask check`: everything CI checks, runnable locally.

#![allow(clippy::print_stdout)]

mod graph;
mod lines;
mod packages;
mod style;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let root = workspace_root();
    match std::env::args().nth(1).as_deref() {
        Some("check") => run_steps(&root, &ALL_STEPS),
        Some("quick") => run_steps(&root, &QUICK_STEPS),
        Some("hooks") => install_hooks(&root),
        _ => {
            eprintln!("usage: cargo xtask check | quick | hooks");
            ExitCode::from(2)
        }
    }
}

const QUICK_STEPS: [(&str, Step); 3] = [
    ("format", format),
    ("lints", lints),
    ("code style", style::check),
];

const ALL_STEPS: [(&str, Step); 7] = [
    ("format", format),
    ("lints", lints),
    ("tests", tests),
    ("code style", style::check),
    ("crate graph", graph::check),
    ("line budgets", lines::check),
    ("package count", packages::check),
];

fn run_steps(root: &Path, steps: &[(&str, Step)]) -> ExitCode {
    let mut failed = 0;
    for (name, step) in steps {
        match step(root) {
            Ok(()) => println!("ok    {name}"),
            Err(message) => {
                failed += 1;
                println!("FAIL  {name}\n{message}");
            }
        }
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

type Step = fn(&Path) -> Result<(), String>;

fn format(root: &Path) -> Result<(), String> {
    cargo(root, &["fmt", "--all", "--check"])
}

fn lints(root: &Path) -> Result<(), String> {
    cargo(
        root,
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    )
}

fn tests(root: &Path) -> Result<(), String> {
    cargo(root, &["test", "--workspace", "--quiet", "--no-fail-fast"])
}

fn install_hooks(root: &Path) -> ExitCode {
    let status = Command::new("git")
        .args(["config", "core.hooksPath", ".githooks"])
        .current_dir(root)
        .status();
    if status.is_ok_and(|status| status.success()) {
        println!(
            "hooks installed: pre-commit runs `cargo xtask quick`, pre-push runs `cargo xtask check`"
        );
        ExitCode::SUCCESS
    } else {
        eprintln!("could not set core.hooksPath");
        ExitCode::FAILURE
    }
}

fn workspace_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .map_or(manifest.clone(), Path::to_path_buf)
}

pub(crate) fn cargo(root: &Path, arguments: &[&str]) -> Result<(), String> {
    let status = Command::new(env!("CARGO"))
        .args(arguments)
        .current_dir(root)
        .status()
        .map_err(|error| format!("cannot run cargo: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("cargo {} failed", arguments.join(" ")))
    }
}
