//! Ctrl+V: an image from the clipboard becomes `[Image #N]` in the input and goes to the model
//! with the message. The terminal pastes only text, so the image is read here, the way each
//! system allows: `osascript` on macOS, `wl-paste` or `xclip` on Linux, PowerShell on Windows.

use std::path::Path;
use std::process::{Command, Stdio};

use wick_wire::{BlobRef, ContentBlock};

use super::Interface;
use crate::paths::Paths;

const MEDIA_TYPE: &str = "image/png";

impl Interface {
    pub(super) fn paste_image(&mut self) {
        if self.sees_images == Some(false) {
            self.say(&format!(
                "{} does not take images; /model can switch to one that does",
                self.model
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
        if self.sees_images == Some(false) && !images.is_empty() {
            self.say(&format!(
                "{} does not take images; sent without them",
                self.model
            ));
            return Vec::new();
        }
        images
            .into_iter()
            .enumerate()
            .filter(|(index, _)| prompt.contains(&format!("[Image #{}]", index + 1)))
            .map(|(_, data)| ContentBlock::Image {
                media_type: MEDIA_TYPE.into(),
                data,
            })
            .collect()
    }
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
