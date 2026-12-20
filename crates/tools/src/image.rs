//! `image_generate`: makes an image with the backend from the `[images]` config and saves it in
//! the project.

use std::fmt::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use serde_json::{Value, json};
use wick_wire::images::{media_type, png_size};
use wick_wire::{
    BlobRef, Client, ContentBlock, ImageBackend, ImageRequest, InputImage, Size, ToolSpec,
};

use crate::{ToolContext, ToolOutput};

pub const NAME: &str = "image_generate";
const MOST_INPUTS: usize = 16;
const LARGEST_INPUT: u64 = 20 * 1024 * 1024;
const CANCEL_CHECK: Duration = Duration::from_millis(100);

/// The tool as the model sees it; offered only when a backend is set up.
pub fn spec(backend: &ImageBackend) -> ToolSpec {
    ToolSpec {
        name: NAME.into(),
        description: "Generate an image from a prompt and save it as a file in the project, or \
edit the images in `input_images`. Call it only when the user asks for an image. One image per \
call."
            .into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "prompt": {"type": "string", "description": "What to draw, or for edits, what to change."},
                "path": {"type": "string", "description": "Where to save it in the project, such as assets/logo.png."},
                "size": {"type": "string", "description": format!("WIDTHxHEIGHT, default {}.", backend.size)},
                "input_images": {
                    "type": "array",
                    "items": {"type": "string"},
                    "description": "Project images to edit or use as references.",
                },
            },
            "required": ["prompt", "path"],
            "additionalProperties": false,
        }),
    }
}

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    match generate_and_save(arguments, context) {
        Ok(output) => output,
        Err(error) => ToolOutput::error(error),
    }
}

fn generate_and_save(arguments: &Value, context: &ToolContext) -> Result<ToolOutput, String> {
    let backend = context
        .media
        .get()
        .and_then(|media| media.image.as_deref())
        .ok_or("no backend that makes images; /status says why")?;
    let prompt = arguments["prompt"]
        .as_str()
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
        .ok_or("prompt and path are required")?;
    let path = arguments["path"]
        .as_str()
        .ok_or("prompt and path are required")?;
    let size = match arguments["size"].as_str() {
        Some(text) => Size::parse(text)?,
        None => backend.size,
    };
    let target = inside_project(context, path)?;
    if target.is_dir() {
        return Err(format!(
            "{} is a folder; give a file name",
            context.show(&target)
        ));
    }
    let inputs = read_inputs(&arguments["input_images"], context)?;
    let bytes = generate(backend, prompt, size, inputs, &context.cancel)?;
    save(context, &target, &bytes, size, backend)
}

/// The path inside the project, with `..` resolved; links that lead out are refused too.
pub(crate) fn inside_project(context: &ToolContext, raw: &str) -> Result<PathBuf, String> {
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

fn read_inputs(list: &Value, context: &ToolContext) -> Result<Vec<InputImage>, String> {
    let Some(list) = list.as_array() else {
        return Ok(Vec::new());
    };
    if list.len() > MOST_INPUTS {
        return Err(format!("at most {MOST_INPUTS} input images"));
    }
    list.iter()
        .map(|entry| read_input(entry.as_str().ok_or("input_images are paths")?, context))
        .collect()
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

/// Runs the request on its own thread so Esc can stop waiting for it.
fn generate(
    backend: &ImageBackend,
    prompt: &str,
    size: Size,
    inputs: Vec<InputImage>,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let (sender, receiver) = channel();
    let backend = backend.clone();
    let prompt = prompt.to_owned();
    std::thread::spawn(move || {
        let request = ImageRequest {
            prompt: &prompt,
            size,
            inputs: &inputs,
        };
        let _ = sender.send(Client::new().generate_image(&backend, &request));
    });
    loop {
        match receiver.recv_timeout(CANCEL_CHECK) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) if cancel.load(Ordering::Relaxed) => {
                return Err("cancelled; nothing was saved".into());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err("image generation stopped without an answer".into());
            }
        }
    }
}

fn save(
    context: &ToolContext,
    target: &Path,
    bytes: &[u8],
    requested: Size,
    backend: &ImageBackend,
) -> Result<ToolOutput, String> {
    let media_type = media_type(bytes).ok_or_else(|| {
        format!(
            "{} returned something that is not an image",
            backend.api.name()
        )
    })?;
    let extension = media_type
        .trim_start_matches("image/")
        .replace("jpeg", "jpg");
    let path = with_real_extension(target, &extension);
    let existed = path.exists();
    write_file(&path, bytes).map_err(|error| format!("{}: {error}", context.show(&path)))?;
    let size =
        png_size(bytes).map_or_else(|| format!("{requested} asked"), |size| size.to_string());
    let verb = if existed { "overwrote" } else { "created" };
    let mut text = format!(
        "{verb} {} ({size}, {} KB, {})",
        context.show(&path),
        bytes.len().div_ceil(1024),
        backend.label()
    );
    if path != target {
        let _ = write!(
            text,
            "; saved as .{extension}, the format the backend returned"
        );
    }
    Ok(ToolOutput {
        text,
        is_error: false,
        images: context
            .blobs
            .as_deref()
            .and_then(|blobs| BlobRef::store(blobs, bytes, &extension).ok())
            .map(|data| ContentBlock::Image {
                media_type: media_type.into(),
                data,
            })
            .into_iter()
            .collect(),
    })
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

#[cfg(test)]
mod tests;
