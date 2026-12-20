use std::path::Path;

const FILE_TARGET: usize = 300;

/// Crates whose size is reported, counting code before the test module. Budgets are off for
/// now: sizes are printed, not enforced.
const CRATES: &[&str] = &["protocol", "wire", "agent", "tools", "plugins", "wick"];

#[expect(
    clippy::unnecessary_wraps,
    reason = "every check has the same signature"
)]
pub fn check(root: &Path) -> Result<(), String> {
    for krate in CRATES {
        let mut total = 0;
        for file in rust_files(&root.join("crates").join(krate).join("src")) {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let lines = code_lines(&text);
            total += lines;
            let name = file.strip_prefix(root).unwrap_or(&file).display();
            if lines > FILE_TARGET {
                println!("note  {name}: {lines} lines, target {FILE_TARGET}");
            }
        }
        if total > 0 {
            println!("size  crate {krate}: {total} lines");
        }
    }
    Ok(())
}

/// Lines before the test module; tests live at the end of a file.
fn code_lines(text: &str) -> usize {
    text.lines()
        .take_while(|line| line.trim() != "#[cfg(test)]")
        .count()
}

pub fn rust_files(directory: &Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut files = Vec::new();
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_module_does_not_count() {
        assert_eq!(code_lines("fn a() {}\n\n#[cfg(test)]\nmod tests {}\n"), 2);
    }
}
