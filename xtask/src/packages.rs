use std::collections::BTreeSet;
use std::path::Path;
use std::process::Command;

const LIMIT: usize = 110;
const TARGETS: &[&str] = &[
    "aarch64-apple-darwin",
    "x86_64-unknown-linux-musl",
    "aarch64-unknown-linux-musl",
    "x86_64-pc-windows-msvc",
];

/// Third-party packages that end up in the release binary, per target.
pub fn check(root: &Path) -> Result<(), String> {
    let mut errors = Vec::new();
    for target in TARGETS {
        let count = count_packages(root, target)?;
        if count > LIMIT {
            errors.push(format!("  {target}: {count} packages, limit {LIMIT}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
}

fn count_packages(root: &Path, target: &str) -> Result<usize, String> {
    let output = Command::new(env!("CARGO"))
        .args([
            "tree",
            "--package",
            "wick-cli",
            "--edges",
            "normal",
            "--prefix",
            "none",
        ])
        .args(["--target", target, "--format", "{p}"])
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot run cargo tree: {error}"))?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let packages: BTreeSet<&str> = text
        .lines()
        .map(|line| line.trim_end_matches(" (*)"))
        .filter(|line| !line.contains(env!("CARGO_MANIFEST_DIR").trim_end_matches("/xtask")))
        .collect();
    Ok(packages.len())
}
