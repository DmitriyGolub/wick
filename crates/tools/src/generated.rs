//! What the image and video tools share: the prompt and the file to save, project images to
//! send along, a wait that Esc stops, and writing the result.

use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use serde_json::Value;
use wick_wire::InputImage;
use wick_wire::images::media_type;

use crate::ToolContext;

const LARGEST_INPUT: u64 = 20 * 1024 * 1024;
const CANCEL_CHECK: Duration = Duration::from_millis(100);

/// The prompt and the file to save to, inside the project and with `extension` when one is
/// given.
pub(crate) fn prompt_and_target<'arguments>(
    arguments: &'arguments Value,
    context: &ToolContext,
    extension: Option<&str>,
) -> Result<(&'arguments str, PathBuf), String> {
    let prompt = arguments["prompt"]
        .as_str()
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
        .ok_or("prompt and path are required")?;
    let path = arguments["path"]
        .as_str()
        .ok_or("prompt and path are required")?;
    let mut target = inside_project(context, path)?;
    if let Some(extension) = extension {
        target = with_real_extension(&target, extension);
    }
    if target.is_dir() {
        return Err(format!(
            "{} is a folder; give a file name",
            context.show(&target)
        ));
    }
    Ok((prompt, target))
}

/// The path inside the project, with `..` resolved; links that lead out are refused too.
fn inside_project(context: &ToolContext, raw: &str) -> Result<PathBuf, String> {
    let mut path = PathBuf::new();
    for part in context.resolve(raw).components() {
        match part {
            Component::ParentDir => {
                path.pop();
            }
            Component::CurDir => {}
            other => path.push(other),
        }
    }
    let real_root = context.root.canonicalize().unwrap_or(context.root.clone());
    let real_existing = path
        .ancestors()
        .find(|ancestor| ancestor.exists())
        .and_then(|ancestor| ancestor.canonicalize().ok());
    let inside = path.starts_with(&context.root)
        && real_existing.is_none_or(|existing| existing.starts_with(&real_root));
    if inside {
        Ok(path)
    } else {
        Err(format!(
            "{raw} is outside the project; generated files go inside it"
        ))
    }
}

/// A project image to send along, up to 20 MB.
pub(crate) fn read_input(raw: &str, context: &ToolContext) -> Result<InputImage, String> {
    let path = inside_project(context, raw)?;
    let length = std::fs::metadata(&path)
        .map_err(|error| format!("{raw}: {error}"))?
        .len();
    if length > LARGEST_INPUT {
        return Err(format!("{raw} is larger than 20 MB"));
    }
    let bytes = std::fs::read(&path).map_err(|error| format!("{raw}: {error}"))?;
    let media_type =
        media_type(&bytes).ok_or_else(|| format!("{raw} is not a PNG, JPEG, WebP or GIF image"))?;
    Ok(InputImage { media_type, bytes })
}

/// Waits for the generation thread's answer; Esc stops the wait, and the thread with it where
/// it listens.
pub(crate) fn wait_for<Made>(
    receiver: &Receiver<Result<Made, String>>,
    cancel: &AtomicBool,
    kind: &str,
) -> Result<Made, String> {
    loop {
        match receiver.recv_timeout(CANCEL_CHECK) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) if cancel.load(Ordering::Relaxed) => {
                return Err("cancelled; nothing was saved".into());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err(format!("{kind} generation stopped without an answer"));
            }
        }
    }
}

pub(crate) fn with_real_extension(target: &Path, extension: &str) -> PathBuf {
    let current = target
        .extension()
        .map(|current| current.to_string_lossy().to_lowercase());
    match current.as_deref() {
        Some(current) if current == extension || (current == "jpeg" && extension == "jpg") => {
            target.to_path_buf()
        }
        _ => target.with_extension(extension),
    }
}

pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let partial = path.with_extension("wick-partial");
    std::fs::write(&partial, bytes)?;
    std::fs::rename(&partial, path)
}
