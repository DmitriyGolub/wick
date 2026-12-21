//! Text files on disk: decoding that remembers BOM and line endings, atomic writes.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const BOM: &str = "\u{feff}";
pub const NOT_UTF8: &str = "not UTF-8 text";

/// File text with LF line endings plus what is needed to write it back unchanged.
pub struct TextFile {
    pub text: String,
    bom: bool,
    crlf: bool,
}

impl TextFile {
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = fs::read(path).map_err(|error| format!("cannot read: {error}"))?;
        if bytes.iter().take(8000).any(|byte| *byte == 0) {
            return Err("binary file".into());
        }
        let raw = String::from_utf8(bytes).map_err(|_| NOT_UTF8.to_owned())?;
        Ok(Self::parse(&raw))
    }

    pub fn parse(raw: &str) -> Self {
        let bom = raw.starts_with(BOM);
        let body = raw.strip_prefix(BOM).unwrap_or(raw);
        let crlf = body.contains("\r\n");
        let text = if crlf {
            body.replace("\r\n", "\n")
        } else {
            body.to_owned()
        };
        Self { text, bom, crlf }
    }

    /// New content in the same style as this file.
    pub fn render(&self, text: &str) -> String {
        let mut output = String::with_capacity(text.len() + 8);
        if self.bom {
            output.push_str(BOM);
        }
        if self.crlf {
            output.push_str(&text.replace("\r\n", "\n").replace('\n', "\r\n"));
        } else {
            output.push_str(text);
        }
        output
    }
}

/// H1: write next to the target, then rename. Follows symlinks and keeps permissions.
pub fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    let target = real_target(path);
    let directory = target.parent().ok_or("path has no folder")?;
    fs::create_dir_all(directory).map_err(|error| format!("cannot create folder: {error}"))?;
    let name = target
        .file_name()
        .ok_or("path has no file name")?
        .to_string_lossy();
    let temporary = directory.join(format!(".{name}.wick-{}", std::process::id()));
    let result = write_and_rename(&temporary, &target, content);
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
        return fs::write(&target, content).map_err(|error| format!("cannot write: {error}"));
    }
    result
}

fn write_and_rename(temporary: &Path, target: &Path, content: &str) -> Result<(), String> {
    let mut file = fs::File::create(temporary).map_err(|error| error.to_string())?;
    file.write_all(content.as_bytes())
        .map_err(|error| error.to_string())?;
    file.sync_all().map_err(|error| error.to_string())?;
    if let Ok(metadata) = fs::metadata(target) {
        fs::set_permissions(temporary, metadata.permissions())
            .map_err(|error| error.to_string())?;
    }
    fs::rename(temporary, target).map_err(|error| error.to_string())
}

fn real_target(path: &Path) -> PathBuf {
    match fs::read_link(path) {
        Ok(link) if link.is_absolute() => link,
        Ok(link) => path
            .parent()
            .map_or(link.clone(), |directory| directory.join(link)),
        Err(_) => path.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_bom_and_crlf() {
        let file = TextFile::parse("\u{feff}a\r\nb\r\n");
        assert_eq!(file.text, "a\nb\n");
        assert_eq!(file.render("a\nc\n"), "\u{feff}a\r\nc\r\n");
    }

    #[test]
    fn writes_through_a_symlink() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("AGENTS.md");
        fs::write(&target, "old").unwrap();
        #[cfg(unix)]
        {
            let link = directory.path().join("CLAUDE.md");
            std::os::unix::fs::symlink("AGENTS.md", &link).unwrap();
            write_atomic(&link, "new").unwrap();
            assert!(
                fs::symlink_metadata(&link)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
            assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        }
    }
}
