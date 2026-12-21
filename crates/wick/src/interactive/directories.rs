//! `/add-dir PATH`: another folder the model may change for the rest of the session, inside the
//! sandbox and without the question a write outside the project gets.

use std::path::{Path, PathBuf};

use super::Interface;
use crate::paths::shown;

/// Adds the folder, or lists the added ones when no path is given.
pub fn add(interface: &mut Interface, path: Option<&str>) {
    let Some(session) = interface.session.as_mut() else {
        return;
    };
    let Some(path) = path else {
        let added = session.agent.permissions.added_directories().to_vec();
        if added.is_empty() {
            interface.say("no folders added; /add-dir PATH adds one for this session");
        }
        for folder in added {
            interface.say(&format!("added {}", shown(&folder)));
        }
        return;
    };
    let folder = match resolved(&interface.root, path) {
        Ok(folder) => folder,
        Err(problem) => {
            interface.say(&problem);
            return;
        }
    };
    let root = interface
        .root
        .canonicalize()
        .unwrap_or_else(|_| interface.root.clone());
    if folder.starts_with(root) {
        interface.say("that folder is inside the project already");
        return;
    }
    session.agent.permissions.add_directory(folder.clone());
    session.tools.add_directory(folder.clone());
    let shown_folder = shown(&folder);
    interface.shell_notes.push(format!(
        "[wick: the user added the folder {} to this session: read and change files there as in \
         the project, with absolute paths.]",
        folder.display()
    ));
    interface.say(&format!(
        "added {shown_folder}: readable and writable for this session, sandbox included"
    ));
}

/// `path` from the project folder, `~/` from home, as the folder it really is.
fn resolved(root: &Path, path: &str) -> Result<PathBuf, String> {
    let expanded = match path.strip_prefix("~/") {
        Some(rest) => crate::paths::home()
            .ok_or("no home folder to expand ~ in")?
            .join(rest),
        None => root.join(path),
    };
    let folder = expanded
        .canonicalize()
        .map_err(|error| format!("cannot add {path}: {error}"))?;
    if folder.is_dir() {
        Ok(folder)
    } else {
        Err(format!("{path} is not a folder"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_resolve_from_the_project_and_must_be_folders() {
        let base = tempfile::tempdir().unwrap();
        let root = base.path().join("app");
        let shared = base.path().join("shared");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(shared.join("file.txt"), "").unwrap();
        let found = resolved(&root, "../shared").unwrap();
        assert_eq!(found, shared.canonicalize().unwrap());
        assert!(
            resolved(&root, "../shared/file.txt")
                .unwrap_err()
                .contains("not a folder")
        );
        assert!(
            resolved(&root, "../missing")
                .unwrap_err()
                .starts_with("cannot add")
        );
    }
}
