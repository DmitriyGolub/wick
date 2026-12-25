//! A check after `write` and `edit` of a JavaScript or TypeScript file: each relative import
//! must name a file that exists. Small models often get `../` paths wrong and then try one
//! wrong path after another; the note names the file that does exist and the path to write.

use std::path::{Component, Path, PathBuf};

const SOURCE_EXTENSIONS: [&str; 6] = ["ts", "tsx", "js", "jsx", "mjs", "cjs"];
/// Files looked at when searching the project for the file an import meant.
const MOST_FILES: usize = 20_000;
/// Files named in one suggestion.
const MOST_SUGGESTIONS: usize = 3;

/// The note for the model when `text`, the new content of `file`, imports a relative path that
/// names no file.
pub fn check(file: &Path, text: &str, root: &Path) -> Option<String> {
    let extension = file.extension()?.to_str()?;
    if !SOURCE_EXTENSIONS.contains(&extension) {
        return None;
    }
    let directory = file.parent()?;
    let broken: Vec<String> = specifiers(text)
        .into_iter()
        .filter(|specifier| !resolves(directory, specifier))
        .map(|specifier| advice(&specifier, directory, root))
        .collect();
    if broken.is_empty() {
        return None;
    }
    Some(format!("[wick: {}]", broken.join("; ")))
}

/// The quoted relative paths after `from`, `import` or `require(` in `text`.
fn specifiers(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let imports = trimmed.starts_with("import")
            || trimmed.starts_with("export")
            || line.contains("require(")
            || line.contains("import(")
            || trimmed.starts_with("} from");
        if !imports {
            continue;
        }
        for quote in ['\'', '"', '`'] {
            let mut parts = line.split(quote);
            parts.next();
            while let Some(inside) = parts.next() {
                if inside.starts_with("./") || inside.starts_with("../") {
                    found.push(inside.to_owned());
                }
                parts.next();
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

fn resolves(directory: &Path, specifier: &str) -> bool {
    let base = directory.join(specifier);
    if base.is_file() {
        return true;
    }
    let with_extension = SOURCE_EXTENSIONS.iter().any(|extension| {
        let mut name = base.as_os_str().to_owned();
        name.push(format!(".{extension}"));
        PathBuf::from(name).is_file() || base.join(format!("index.{extension}")).is_file()
    });
    let compiled_name = ["js", "jsx", "mjs"].iter().any(|compiled| {
        base.extension()
            .is_some_and(|extension| extension == *compiled)
    }) && ["ts", "tsx"]
        .iter()
        .any(|source| base.with_extension(source).is_file());
    with_extension || compiled_name
}

fn advice(specifier: &str, directory: &Path, root: &Path) -> String {
    let name = Path::new(specifier)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let keeps_js = Path::new(specifier)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("js"));
    let matches: Vec<String> = same_named_files(root, name)
        .iter()
        .filter_map(|target| {
            let shown = target
                .strip_prefix(root)
                .unwrap_or(target)
                .to_string_lossy()
                .replace('\\', "/");
            let written = relative(
                directory,
                &target.with_extension(if keeps_js { "js" } else { "" }),
            )?;
            Some(format!(
                "{shown} is '{}' from here",
                written.trim_end_matches('.')
            ))
        })
        .take(MOST_SUGGESTIONS)
        .collect();
    if matches.is_empty() {
        return format!("import '{specifier}' names no file in the project");
    }
    format!("import '{specifier}' names no file; {}", matches.join(", "))
}

fn same_named_files(root: &Path, name: &str) -> Vec<PathBuf> {
    if name.is_empty() {
        return Vec::new();
    }
    ignore::WalkBuilder::new(root)
        .build()
        .take(MOST_FILES)
        .filter_map(Result::ok)
        .map(ignore::DirEntry::into_path)
        .filter(|path| {
            path.file_stem().is_some_and(|stem| stem == name)
                && path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| SOURCE_EXTENSIONS.contains(&extension))
        })
        .collect()
}

/// `target` written relative to `directory`, starting with `./` or `../`.
fn relative(directory: &Path, target: &Path) -> Option<String> {
    let directory = directory.canonicalize().ok()?;
    let from: Vec<Component> = directory.components().collect();
    let parent = target.parent()?.canonicalize().ok()?;
    let to: Vec<Component> = parent
        .components()
        .chain(target.file_name().map(Component::Normal))
        .collect();
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(left, right)| left == right)
        .count();
    let ups = from.len() - shared;
    let rest: Vec<String> = to[shared..]
        .iter()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    let lead = if ups == 0 {
        "./".to_owned()
    } else {
        "../".repeat(ups)
    };
    Some(format!("{lead}{}", rest.join("/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        for file in ["src/config.ts", "src/world/rng.ts", "tests/a.test.ts"] {
            let path = folder.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "export const a = 1\n").unwrap();
        }
        folder
    }

    #[test]
    fn a_wrong_relative_import_is_named_with_the_path_that_works() {
        let folder = project();
        let file = folder.path().join("src/world/dungeon.ts");
        let text = "import { TILE } from '../src/config'\nimport { createRng } from './rng'\n";
        let note = check(&file, text, folder.path()).unwrap();
        assert_eq!(
            note,
            "[wick: import '../src/config' names no file; src/config.ts is '../config' from here]"
        );
        let test = folder.path().join("tests/a.test.ts");
        let text = "import { a } from '../ecs/rng.js'\n";
        let note = check(&test, text, folder.path()).unwrap();
        assert!(note.contains("'../src/world/rng.js' from here"), "{note}");
    }

    #[test]
    fn imports_that_resolve_or_other_files_say_nothing() {
        let folder = project();
        let file = folder.path().join("src/world/dungeon.ts");
        let text = "import { a } from '../config'\nimport { b } from './rng.js'\nimport { Application } from 'pixi.js'\n";
        assert_eq!(check(&file, text, folder.path()), None);
        let readme = folder.path().join("README.md");
        assert_eq!(
            check(&readme, "import x from '../nothing'\n", folder.path()),
            None
        );
        let note = check(&file, "import { z } from './missing'\n", folder.path()).unwrap();
        assert!(note.contains("names no file in the project"), "{note}");
    }
}
