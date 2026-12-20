//! Video generation as a long job: start it, poll with a growing pause, then download the MP4.
//! `OpenRouter` runs `/videos` jobs; Gemini Omni runs as a background interaction.

mod mp4;
mod shapes;

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use crate::Client;
use crate::images::{InputImage, Size};
use crate::media::{MediaApi, authorized, error_message};

pub use mp4::{Mp4Facts, mp4_facts};
use shapes::Started;

const LARGEST_VIDEO: u64 = 1024 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(120);
const LONGEST_PAUSE: Duration = Duration::from_secs(20);
const CANCEL_CHECK: Duration = Duration::from_millis(100);
const POLL_FAILURES_ALLOWED: u32 = 3;

/// Where and how to make videos, from `[media] video`.
#[derive(Debug, Clone)]
pub struct VideoBackend {
    pub api: MediaApi,
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    pub size: Option<Size>,
    pub seconds: Option<u32>,
    /// The longest wait for one video, start to download.
    pub max_wait: Duration,
    /// The first pause between polls; it grows by half each time up to 20 seconds.
    pub poll_every: Duration,
    /// Dollars per second of video, when known.
    pub price: Option<f64>,
}

impl VideoBackend {
    /// What the tool line says: `openrouter/google/veo-3.1`.
    pub fn label(&self) -> String {
        format!("{}/{}", self.api.name(), self.model)
    }
}

pub struct VideoRequest<'a> {
    pub prompt: &'a str,
    pub seconds: Option<u32>,
    pub size: Option<Size>,
    /// The first frame to animate.
    pub input: Option<&'a InputImage>,
}

/// Where a job stands after one answer.
#[derive(Debug, Clone, PartialEq)]
pub enum JobState {
    Running {
        step: String,
        percent: Option<f64>,
    },
    /// Done; the file waits at the content address.
    Ready {
        cost: Option<f64>,
    },
    /// Done, with the video in the answer as base64.
    Inline(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Video {
    pub bytes: Vec<u8>,
    /// What the provider charged, when it says.
    pub cost: Option<f64>,
}

impl Client {
    /// Makes one video. Blocks until it is ready, failed, cancelled through `cancel`, or the
    /// backend's `max_wait` ran out; the last two cancel the job where the API allows it.
    /// `progress` hears short updates such as `generating 40%`.
    pub fn generate_video(
        &self,
        backend: &VideoBackend,
        request: &VideoRequest,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Video, String> {
        let deadline = Instant::now() + backend.max_wait;
        progress("starting");
        let answer = self.video_post(
            backend,
            &shapes::submit_url(backend)?,
            &shapes::body(backend, request),
        )?;
        let Started { id, mut state } = shapes::started(backend.api, &answer)?;
        let mut pause = backend.poll_every;
        let mut failures = 0;
        loop {
            match state {
                JobState::Running { step, percent } => progress(&running_label(&step, percent)),
                JobState::Ready { cost } => {
                    progress("downloading");
                    let bytes = self.video_download(backend, &id, deadline)?;
                    return Ok(Video { bytes, cost });
                }
                JobState::Inline(data) => return decode(backend.api, &data),
                JobState::Failed(reason) => {
                    return Err(format!(
                        "{}: the video failed: {reason}",
                        backend.api.name()
                    ));
                }
            }
            if let Err(reason) = wait(pause, cancel, deadline) {
                self.cancel_video(backend, &id);
                return Err(reason);
            }
            pause = (pause * 3 / 2).min(LONGEST_PAUSE);
            let url = shapes::poll_url(backend, &id);
            state = match self.media_get(&url, backend.api, backend.api_key.as_deref()) {
                Ok(answer) => {
                    failures = 0;
                    shapes::state(backend.api, &answer)
                }
                Err(error) if failures >= POLL_FAILURES_ALLOWED => {
                    return Err(format!(
                        "{error}; job {id} may still finish at the provider"
                    ));
                }
                Err(error) => {
                    failures += 1;
                    JobState::Running {
                        step: format!("retrying after: {error}"),
                        percent: None,
                    }
                }
            };
        }
    }

    /// Asks the provider to stop a job; `OpenRouter` has no way to, so the job runs on there.
    pub fn cancel_video(&self, backend: &VideoBackend, id: &str) -> bool {
        let Some(url) = shapes::cancel_url(backend, id) else {
            return false;
        };
        let request = self
            .agent()
            .post(&url)
            .config()
            .timeout_global(Some(Duration::from_secs(10)))
            .build()
            .header("content-type", "application/json");
        authorized(request, backend.api, backend.api_key.as_deref())
            .send("{}")
            .is_ok_and(|response| response.status().is_success())
    }

    fn video_post(&self, backend: &VideoBackend, url: &str, body: &Value) -> Result<Value, String> {
        let name = backend.api.name();
        let request = self
            .agent()
            .post(url)
            .config()
            .timeout_global(Some(REQUEST_TIMEOUT))
            .build()
            .header("content-type", "application/json");
        let mut response = authorized(request, backend.api, backend.api_key.as_deref())
            .send(body.to_string())
            .map_err(|error| format!("{name}: {error}"))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(LARGEST_VIDEO)
            .read_to_string()
            .map_err(|error| format!("{name}: cannot read the answer: {error}"))?;
        if !(200..300).contains(&status) {
            return Err(format!(
                "{name} answered {status}: {}",
                error_message(&text)
            ));
        }
        serde_json::from_str(&text)
            .map_err(|error| format!("{name}: the answer is not JSON: {error}"))
    }

    fn video_download(
        &self,
        backend: &VideoBackend,
        id: &str,
        deadline: Instant,
    ) -> Result<Vec<u8>, String> {
        let name = backend.api.name();
        let url = format!("{}/content?index=0", shapes::poll_url(backend, id));
        let left = deadline
            .saturating_duration_since(Instant::now())
            .max(REQUEST_TIMEOUT);
        let request = self
            .agent()
            .get(&url)
            .config()
            .timeout_global(Some(left))
            .build();
        let mut response = authorized(request, backend.api, backend.api_key.as_deref())
            .call()
            .map_err(|error| format!("{name}: cannot download the video: {error}"))?;
        let status = response.status().as_u16();
        if status != 200 {
            let text = response.body_mut().read_to_string().unwrap_or_default();
            return Err(format!(
                "{name}: the download answered {status}: {}",
                error_message(&text)
            ));
        }
        response
            .body_mut()
            .with_config()
            .limit(LARGEST_VIDEO)
            .read_to_vec()
            .map_err(|error| format!("{name}: cannot download the video: {error}"))
    }
}

fn running_label(step: &str, percent: Option<f64>) -> String {
    match percent {
        Some(percent) => format!("{step} {percent:.0}%"),
        None => step.to_owned(),
    }
}

/// Sleeps `pause`, waking early to give up when `cancel` is set or the deadline passes.
fn wait(pause: Duration, cancel: &AtomicBool, deadline: Instant) -> Result<(), String> {
    let until = Instant::now() + pause;
    while Instant::now() < until {
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled; nothing was saved".into());
        }
        if Instant::now() >= deadline {
            return Err(
                "gave up waiting for the video; max_wait_secs under [media.video] allows more"
                    .into(),
            );
        }
        std::thread::sleep(CANCEL_CHECK.min(until.saturating_duration_since(Instant::now())));
    }
    Ok(())
}

fn decode(api: MediaApi, data: &str) -> Result<Video, String> {
    let bytes = STANDARD.decode(data.trim()).map_err(|error| {
        format!(
            "{} returned a video that is not valid base64: {error}",
            api.name()
        )
    })?;
    Ok(Video { bytes, cost: None })
}

#[cfg(test)]
mod tests;
