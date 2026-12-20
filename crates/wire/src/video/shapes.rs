//! The request bodies and answers of each video API: `OpenRouter`'s `/videos` jobs and Gemini
//! Omni through the Interactions API.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::{JobState, VideoBackend, VideoRequest};
use crate::media::MediaApi;

/// A started job: its id and the state the start answer already gave.
#[derive(Debug, Clone, PartialEq)]
pub struct Started {
    pub id: String,
    pub state: JobState,
}

pub fn submit_url(backend: &VideoBackend) -> Result<String, String> {
    let base = backend.base_url.trim_end_matches('/');
    match backend.api {
        MediaApi::OpenRouter => Ok(format!("{base}/videos")),
        MediaApi::Gemini => Ok(format!("{base}/interactions")),
        other => Err(format!("{} does not make videos", other.name())),
    }
}

pub fn poll_url(backend: &VideoBackend, id: &str) -> String {
    let base = backend.base_url.trim_end_matches('/');
    match backend.api {
        MediaApi::Gemini => format!("{base}/interactions/{id}"),
        _ => format!("{base}/videos/{id}"),
    }
}

/// Where a job is stopped; `OpenRouter` documents no way to cancel a video job.
pub fn cancel_url(backend: &VideoBackend, id: &str) -> Option<String> {
    let base = backend.base_url.trim_end_matches('/');
    (backend.api == MediaApi::Gemini).then(|| format!("{base}/interactions/{id}/cancel"))
}

pub fn body(backend: &VideoBackend, request: &VideoRequest) -> Value {
    match backend.api {
        MediaApi::Gemini => gemini_body(backend, request),
        _ => openrouter_body(backend, request),
    }
}

fn openrouter_body(backend: &VideoBackend, request: &VideoRequest) -> Value {
    let mut body = json!({"model": backend.model, "prompt": request.prompt});
    if let Some(seconds) = request.seconds {
        body["duration"] = json!(seconds);
    }
    if let Some(size) = request.size {
        body["size"] = json!(size.to_string());
    }
    if let Some(image) = request.input {
        let url = format!(
            "data:{};base64,{}",
            image.media_type,
            STANDARD.encode(&image.bytes)
        );
        body["frame_images"] = json!([{
            "type": "image_url",
            "image_url": {"url": url},
            "frame_type": "first_frame",
        }]);
    }
    body
}

/// A background interaction, so the answer comes at once and the job is polled and can be
/// cancelled.
fn gemini_body(backend: &VideoBackend, request: &VideoRequest) -> Value {
    let mut input = Vec::new();
    if let Some(image) = request.input {
        input.push(json!({
            "type": "image",
            "data": STANDARD.encode(&image.bytes),
            "mime_type": image.media_type,
        }));
    }
    input.push(json!({"type": "text", "text": request.prompt}));
    let mut format = json!({"type": "video"});
    if let Some(seconds) = request.seconds {
        format["duration"] = json!(format!("{seconds}s"));
    }
    if let Some(size) = request.size {
        let portrait = size.height > size.width;
        format["aspect_ratio"] = json!(if portrait { "9:16" } else { "16:9" });
        format["resolution"] = json!(match size.width.min(size.height) {
            0..=360 => "360p",
            361..=720 => "720p",
            721..=1080 => "1080p",
            _ => "4k",
        });
    }
    json!({
        "model": backend.model,
        "input": input,
        "response_format": format,
        "background": true,
        "store": true,
    })
}

pub fn started(api: MediaApi, answer: &Value) -> Result<Started, String> {
    let id = answer["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| format!("{} started no job: {}", api.name(), short(answer)))?;
    Ok(Started {
        id: id.to_owned(),
        state: state(api, answer),
    })
}

/// The job's state from a start or poll answer.
pub fn state(api: MediaApi, answer: &Value) -> JobState {
    let status = answer["status"].as_str().unwrap_or("pending");
    match (api, status) {
        (MediaApi::Gemini, "completed") => gemini_video(answer).map_or_else(
            || JobState::Failed(format!("finished without a video: {}", short(answer))),
            JobState::Inline,
        ),
        (_, "completed") => JobState::Ready {
            cost: answer["usage"]["cost"].as_f64(),
        },
        (_, "failed" | "cancelled" | "expired" | "incomplete") => {
            let reason = answer["error"]["message"]
                .as_str()
                .or_else(|| answer["error"].as_str())
                .unwrap_or(status);
            JobState::Failed(reason.to_owned())
        }
        _ => JobState::Running {
            step: answer["status_detail"]
                .as_str()
                .unwrap_or(status)
                .replace('_', " "),
            percent: answer["progress"].as_f64(),
        },
    }
}

fn gemini_video(answer: &Value) -> Option<String> {
    answer["steps"]
        .as_array()?
        .iter()
        .filter_map(|step| step["content"].as_array())
        .flatten()
        .find(|content| content["type"] == "video")
        .and_then(|video| video["data"].as_str())
        .map(str::to_owned)
}

fn short(answer: &Value) -> String {
    answer.to_string().chars().take(200).collect()
}
