use std::path::Path;

const FILE_LIMIT: usize = 500;
const FILE_TARGET: usize = 300;

/// Line budgets per crate, counting code before the test module.
const BUDGETS: &[(&str, usize)] = &[
    ("protocol", 500),
    ("wire", 2500),
    ("agent", 2500),
    ("tools", 2000),
    ("plugins", 1500),
    ("wick", 3000),
];

pub fn check(root: &Path) -> Result<(), String> {
    let mut errors = Vec::new();
    for (krate, budget) in BUDGETS {
        let mut total = 0;
        for file in rust_files(&root.join("crates").join(krate).join("src")) {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            let lines = code_lines(&text);
            total += lines;
            let name = file.strip_prefix(root).unwrap_or(&file).display();
            if lines > FILE_LIMIT {
                errors.push(format!("  {name}: {lines} lines, limit {FILE_LIMIT}"));
            } else if lines > FILE_TARGET {
                println!("note  {name}: {lines} lines, target {FILE_TARGET}");
            }
        }
        if total > *budget {
            errors.push(format!("  crate {krate}: {total} lines, budget {budget}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("\n"))
    }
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
