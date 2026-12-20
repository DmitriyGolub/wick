//! `video_generate`: makes a short video with the backend from `[media] video` and saves the
//! MP4 in the project. The model hears the path, length and size, never the frames.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use wick_wire::video::mp4_facts;
use wick_wire::{Client, InputImage, Size, ToolSpec, Video, VideoBackend, VideoRequest};

use crate::image::{inside_project, read_input, with_real_extension, write_file};
use crate::{ToolContext, ToolOutput};

pub const NAME: &str = "video_generate";
const LONGEST_SECONDS: u64 = 60;
const CANCEL_CHECK: Duration = Duration::from_millis(100);

/// The tool as the model sees it; offered only when a backend makes videos.
pub fn spec(backend: &VideoBackend) -> ToolSpec {
    let seconds = backend.seconds.map_or_else(
        || "the model's default".to_owned(),
        |seconds| seconds.to_string(),
    );
    let size = backend
        .size
        .map_or_else(|| "the model's default".to_owned(), |size| size.to_string());
    ToolSpec {
        name: NAME.into(),
        description: "Generate a short video from a prompt and save it as an MP4 file in the \
project. Call it only when the user asks for a video: it takes minutes and costs money. You get \
back the path, length and size, not the frames."
            .into(),
        parameters: json!({
            "type": "object",
            "properties": {
                "prompt": {"type": "string", "description": "The scene, the motion and the sound."},
                "path": {"type": "string", "description": "Where to save it in the project, such as media/intro.mp4."},
                "seconds": {"type": "integer", "description": format!("Length in seconds, default {seconds}.")},
                "size": {"type": "string", "description": format!("WIDTHxHEIGHT such as 1280x720, default {size}.")},
                "input_image": {"type": "string", "description": "A project image to use as the first frame."},
            },
            "required": ["prompt", "path"],
            "additionalProperties": false,
        }),
    }
}

pub fn run(arguments: &Value, context: &ToolContext) -> ToolOutput {
    let output = generate_and_save(arguments, context).unwrap_or_else(ToolOutput::error);
    context.report_progress("");
    output
}

fn generate_and_save(arguments: &Value, context: &ToolContext) -> Result<ToolOutput, String> {
    let backend = context
        .media
        .get()
        .and_then(|media| media.video.clone())
        .ok_or("no backend that makes videos; /status says why")?;
    let prompt = arguments["prompt"]
        .as_str()
        .map(str::trim)
        .filter(|prompt| !prompt.is_empty())
        .ok_or("prompt and path are required")?;
    let path = arguments["path"]
        .as_str()
        .ok_or("prompt and path are required")?;
    let seconds = match arguments["seconds"].as_u64() {
        Some(seconds) if (1..=LONGEST_SECONDS).contains(&seconds) => u32::try_from(seconds).ok(),
        Some(_) => return Err(format!("seconds goes from 1 to {LONGEST_SECONDS}")),
        None => backend.seconds,
    };
    let size = match arguments["size"].as_str() {
        Some(text) => Some(Size::parse(text)?),
        None => backend.size,
    };
    let target = with_real_extension(&inside_project(context, path)?, "mp4");
    if target.is_dir() {
        return Err(format!(
            "{} is a folder; give a file name",
            context.show(&target)
        ));
    }
    let input = arguments["input_image"]
        .as_str()
        .map(|raw| read_input(raw, context))
        .transpose()?;
    let job = Job {
        backend: Arc::clone(&backend),
        prompt: prompt.to_owned(),
        seconds,
        size,
        input,
    };
    let video = generate(job, context)?;
    save(context, &target, &video, &backend)
}

struct Job {
    backend: Arc<VideoBackend>,
    prompt: String,
    seconds: Option<u32>,
    size: Option<Size>,
    input: Option<InputImage>,
}

/// Runs the job on its own thread so Esc stops the wait at once. The thread keeps its own stop
/// flag, which outlives this turn's cancel flag, and with it cancels the job at the provider
/// where the API allows it.
fn generate(job: Job, context: &ToolContext) -> Result<Video, String> {
    let (sender, receiver) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let progress: Arc<Mutex<String>> = Arc::clone(&context.progress);
    std::thread::spawn(move || {
        let request = VideoRequest {
            prompt: &job.prompt,
            seconds: job.seconds,
            size: job.size,
            input: job.input.as_ref(),
        };
        let mut report = |text: &str| {
            if let Ok(mut shown) = progress.lock()
                && !worker_stop.load(Ordering::Relaxed)
            {
                text.clone_into(&mut shown);
            }
        };
        let client = Client::new();
        let result = client.generate_video(&job.backend, &request, &worker_stop, &mut report);
        let _ = sender.send(result);
    });
    loop {
        match receiver.recv_timeout(CANCEL_CHECK) {
            Ok(result) => return result,
            Err(RecvTimeoutError::Timeout) if context.cancel.load(Ordering::Relaxed) => {
                stop.store(true, Ordering::Relaxed);
                return Err("cancelled; nothing was saved".into());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err("video generation stopped without an answer".into());
            }
        }
    }
}

fn save(
    context: &ToolContext,
    target: &std::path::Path,
    video: &Video,
    backend: &VideoBackend,
) -> Result<ToolOutput, String> {
    let facts = mp4_facts(&video.bytes).ok_or_else(|| {
        format!(
            "{} returned something that is not an MP4 video",
            backend.label()
        )
    })?;
    let existed = target.exists();
    write_file(target, &video.bytes)
        .map_err(|error| format!("{}: {error}", context.show(target)))?;
    let mut details = Vec::new();
    details.extend(facts.seconds.map(|seconds| format!("{seconds:.1} s")));
    if let (Some(width), Some(height)) = (facts.width, facts.height) {
        details.push(format!("{width}x{height}"));
    }
    details.push(file_size(video.bytes.len()));
    details.push(backend.label());
    details.extend(video.cost.map(|cost| format!("${cost:.2}")));
    let verb = if existed { "overwrote" } else { "created" };
    Ok(ToolOutput::ok(format!(
        "{verb} {} ({})",
        context.show(target),
        details.join(", ")
    )))
}

fn file_size(bytes: usize) -> String {
    if bytes < 1024 * 1024 {
        format!("{} KB", bytes.div_ceil(1024))
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests;
