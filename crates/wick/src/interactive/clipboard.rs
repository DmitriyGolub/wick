//! Ctrl+V: an image from the clipboard becomes `[Image #N]` in the input and goes to the model
//! with the message. So does a pasted or dragged path to a picture file. The terminal pastes only text, so the image is read here, the way each
//! system allows: `osascript` on macOS, `wl-paste` or `xclip` on Linux, PowerShell on Windows.
//! `/copy` writes text the other way: `pbcopy`, `wl-copy`, `xclip` or `clip`, and the
//! terminal's own clipboard (OSC 52) over SSH or when none of them works.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use wick_wire::{BlobRef, ContentBlock};

use super::Interface;
use crate::paths::Paths;

/// Picture files a pasted path or an `@` pick attaches, with the media type each is sent as.
const PICTURES: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
];

impl Interface {
    /// Pasted text: one path to a picture file attaches it, anything else goes into the input.
    pub(super) fn paste_text(&mut self, text: &str) {
        let label = picture_path(text, &self.root).and_then(|path| self.image_label(&path));
        match label {
            Some(label) => self.editor.insert(&label),
            None => self.editor.paste(text),
        }
    }

    /// Stores the picture at `path` for the next message and returns its `[Image #N]`; none when
    /// it is not a picture or the model takes no images.
    pub(super) fn image_label(&mut self, path: &Path) -> Option<String> {
        if self.model.sees_images == Some(false) {
            return None;
        }
        let extension = picture_extension(path)?;
        let bytes = std::fs::read(path).ok()?;
        let blob = BlobRef::store(&Paths::detect().blobs(), &bytes, &extension).ok()?;
        self.images.push(blob);
        Some(format!("[Image #{}]", self.images.len()))
    }

    pub(super) fn paste_image(&mut self) {
        if self.model.sees_images == Some(false) {
            self.say(&format!(
                "{} does not take images; /model can switch to one that does",
                self.model.name
            ));
            return;
        }
        let Some(bytes) = clipboard_png() else {
            self.say("no image in the clipboard; text pastes with the terminal's own paste");
            return;
        };
        let Ok(blob) = BlobRef::store(&Paths::detect().blobs(), &bytes, "png") else {
            self.say("cannot save the pasted image");
            return;
        };
        self.images.push(blob);
        let label = format!("[Image #{}]", self.images.len());
        self.editor.insert(&label);
    }

    /// The images whose `[Image #N]` label is still in the prompt, in order. A model that does
    /// not take images gets none, and the user is told.
    pub(super) fn take_images(&mut self, prompt: &str) -> Vec<ContentBlock> {
        let images = std::mem::take(&mut self.images);
        if self.model.sees_images == Some(false) && !images.is_empty() {
            self.say(&format!(
                "{} does not take images; sent without them",
                self.model.name
            ));
            return Vec::new();
        }
        images
            .into_iter()
            .enumerate()
            .filter(|(index, _)| prompt.contains(&format!("[Image #{}]", index + 1)))
            .map(|(_, data)| ContentBlock::Image {
                media_type: media_type(&data).into(),
                data,
            })
            .collect()
    }
}

/// The picture file one pasted path names: quotes, `file://` and `\ ` escapes undone, `~`
/// and paths relative to `root` resolved.
fn picture_path(text: &str, root: &Path) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() || text.contains('\n') {
        return None;
    }
    let text = text.strip_prefix("file://").unwrap_or(text);
    let quoted = ['\'', '"']
        .iter()
        .find_map(|quote| text.strip_prefix(*quote)?.strip_suffix(*quote));
    let unescaped = quoted.map_or_else(|| unescape(text), str::to_owned);
    let path = match unescaped.strip_prefix("~/") {
        Some(rest) => PathBuf::from(std::env::var_os("HOME")?).join(rest),
        None => root.join(&unescaped),
    };
    (picture_extension(&path).is_some() && path.is_file()).then_some(path)
}

/// A shell-escaped path as typed: `\ ` is a space, `\(` a bracket.
fn unescape(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character == '\\' {
            output.extend(characters.next());
        } else {
            output.push(character);
        }
    }
    output
}

/// The extension a picture is stored under, `jpeg` written as `jpg`; none for other files.
fn picture_extension(path: &Path) -> Option<String> {
    let extension = path.extension()?.to_str()?.to_lowercase();
    PICTURES
        .iter()
        .any(|(known, _)| *known == extension)
        .then(|| {
            if extension == "jpeg" {
                "jpg".into()
            } else {
                extension
            }
        })
}

/// The media type a stored image is sent as, from its file name.
fn media_type(blob: &BlobRef) -> &'static str {
    let extension = blob.0.rsplit('.').next().unwrap_or_default();
    PICTURES
        .iter()
        .find(|(known, _)| *known == extension)
        .map_or("image/png", |(_, media)| *media)
}

/// Puts `text` on the clipboard; the answer says how, for the user.
pub fn copy_text(text: &str) -> &'static str {
    let over_ssh =
        std::env::var_os("SSH_TTY").is_some() || std::env::var_os("SSH_CONNECTION").is_some();
    if !over_ssh
        && let Some(program) = copy_programs()
            .into_iter()
            .find(|(program, arguments)| pipe_to(program, arguments, text))
    {
        return program.0;
    }
    super::terminal::set_clipboard(&STANDARD.encode(text));
    "the terminal (OSC 52)"
}

fn copy_programs() -> Vec<(&'static str, &'static [&'static str])> {
    if cfg!(target_os = "macos") {
        vec![("pbcopy", &[])]
    } else if cfg!(windows) {
        vec![("clip", &[])]
    } else {
        vec![("wl-copy", &[]), ("xclip", &["-selection", "clipboard"])]
    }
}

fn pipe_to(program: &str, arguments: &[&str], text: &str) -> bool {
    let Ok(mut child) = Command::new(program)
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    let written = child
        .stdin
        .take()
        .is_some_and(|mut input| input.write_all(text.as_bytes()).is_ok());
    child.wait().is_ok_and(|status| status.success()) && written
}

fn clipboard_png() -> Option<Vec<u8>> {
    let file = std::env::temp_dir().join(format!("wick-paste-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let saved = if cfg!(target_os = "macos") {
        macos(&file)
    } else if cfg!(windows) {
        windows(&file)
    } else {
        linux(&file)
    };
    let bytes = saved.then(|| std::fs::read(&file).ok()).flatten();
    let _ = std::fs::remove_file(&file);
    bytes.filter(|bytes| bytes.starts_with(b"\x89PNG"))
}

fn macos(file: &Path) -> bool {
    let script = format!(
        "set png to (the clipboard as «class PNGf»)\nset target to open for access POSIX file \"{}\" with write permission\nwrite png to target\nclose access target",
        file.display()
    );
    quiet(Command::new("osascript").args(["-e", &script]))
}

fn windows(file: &Path) -> bool {
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; $image = [Windows.Forms.Clipboard]::GetImage(); if ($image) {{ $image.Save('{}') }} else {{ exit 1 }}",
        file.display()
    );
    quiet(Command::new("powershell").args(["-NoProfile", "-STA", "-Command", &script]))
}

fn linux(file: &Path) -> bool {
    let commands: [(&str, &[&str]); 2] = [
        ("wl-paste", &["--type", "image/png"]),
        (
            "xclip",
            &["-selection", "clipboard", "-t", "image/png", "-o"],
        ),
    ];
    commands.iter().any(|(program, arguments)| {
        Command::new(program)
            .args(*arguments)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|output| {
                output.status.success() && std::fs::write(file, output.stdout).is_ok()
            })
    })
}

fn quiet(command: &mut Command) -> bool {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_picture_path_is_found_however_it_is_quoted() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        std::fs::write(root.join("my shot (1).PNG"), b"png").unwrap();
        std::fs::write(root.join("notes.txt"), b"text").unwrap();
        let expected = Some(root.join("my shot (1).PNG"));
        assert_eq!(picture_path("my\\ shot\\ \\(1\\).PNG ", root), expected);
        assert_eq!(picture_path("'my shot (1).PNG'", root), expected);
        if cfg!(unix) {
            let absolute = format!("file://{}", root.join("my shot (1).PNG").display());
            assert_eq!(picture_path(&absolute, root), expected);
        }
        assert_eq!(picture_path("notes.txt", root), None);
        assert_eq!(picture_path("missing.png", root), None);
        assert_eq!(picture_path("a.png\nb.png", root), None);
    }

    #[test]
    fn images_go_out_with_the_media_type_of_their_file() {
        assert_eq!(
            picture_extension(Path::new("a/b.JPEG")).as_deref(),
            Some("jpg")
        );
        assert_eq!(picture_extension(Path::new("a/b.svg")), None);
        assert_eq!(media_type(&BlobRef("00ff.jpg".into())), "image/jpeg");
        assert_eq!(media_type(&BlobRef("00ff.webp".into())), "image/webp");
        assert_eq!(media_type(&BlobRef("00ff.png".into())), "image/png");
    }
}
