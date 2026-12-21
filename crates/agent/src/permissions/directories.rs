//! Folders the user added to the session with `/add-dir`: the model may change files there
//! without the question a write outside the project gets.

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

use super::Permissions;

impl Permissions {
    /// Lets writes inside `folder` through like writes inside the project.
    pub fn add_directory(&mut self, folder: PathBuf) {
        if !self.added.contains(&folder) {
            self.added.push(folder);
        }
    }

    pub fn added_directories(&self) -> &[PathBuf] {
        &self.added
    }

    /// The call's `path` is absolute, stays put and lies inside an added folder.
    pub(super) fn writes_inside_added(&self, arguments: &Value) -> bool {
        let path = Path::new(arguments["path"].as_str().unwrap_or_default());
        let stays = !path
            .components()
            .any(|part| matches!(part, Component::ParentDir));
        stays && path.is_absolute() && self.added.iter().any(|folder| path.starts_with(folder))
    }
}
