//! Image generation over HTTP: the `OpenAI` Images API, `OpenRouter`'s `/images`, Gemini's
//! `generateContent` and the A1111-style API of Draw Things.

mod shapes;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::Client;

pub use shapes::{Call, build, decode};

/// Image answers are base64 and large: a 4K PNG is tens of megabytes.
const LARGEST_ANSWER: u64 = 128 * 1024 * 1024;
const PROBE_TIMEOUT: Duration = Duration::from_millis(400);
/// Edit models read the input as the picture to change and need full strength; at less they
/// return a near copy. Plain models lose the shape above about 0.8.
const EDIT_MODEL_WORDS: &[&str] = &["klein", "kontext", "edit"];
const PLAIN_MODEL_STRENGTH: f64 = 0.8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageApi {
    OpenAi,
    OpenRouter,
    Gemini,
    DrawThings,
}

impl ImageApi {
    pub const NAMES: &str = "openai, openrouter, gemini, drawthings";

    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "openai" => Some(Self::OpenAi),
            "openrouter" => Some(Self::OpenRouter),
            "gemini" | "google" => Some(Self::Gemini),
            "drawthings" | "draw-things" => Some(Self::DrawThings),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::OpenRouter => "openrouter",
            Self::Gemini => "gemini",
            Self::DrawThings => "drawthings",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::OpenAi => "https://api.openai.com/v1",
            Self::OpenRouter => "https://openrouter.ai/api/v1",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta",
            Self::DrawThings => "http://127.0.0.1:7860",
        }
    }

    /// Draw Things uses the model loaded in the app; `OpenRouter` has too many to guess one.
    pub fn default_model(self) -> Option<&'static str> {
        match self {
            Self::OpenAi => Some("gpt-image-2.6-sunburst"),
            Self::Gemini => Some("gemini-3.1-flash-image"),
            Self::OpenRouter | Self::DrawThings => None,
        }
    }

    pub fn needs_key(self) -> bool {
        self != Self::DrawThings
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    pub const DEFAULT: Self = Self {
        width: 1024,
        height: 1024,
    };

    /// `1024x768`; each side from 64 to 8192 pixels.
    pub fn parse(text: &str) -> Result<Self, String> {
        let wrong = || format!("size '{text}' should look like 1024x768");
        let (width, height) = text.trim().split_once(['x', 'X', '×']).ok_or_else(wrong)?;
        let side = |value: &str| {
            value
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|pixels| (64..=8192).contains(pixels))
                .ok_or_else(wrong)
        };
        Ok(Self {
            width: side(width)?,
            height: side(height)?,
        })
    }

    pub fn longer_side(self) -> u32 {
        self.width.max(self.height)
    }
}

impl std::fmt::Display for Size {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}x{}", self.width, self.height)
    }
}

/// Where and how to generate images, from the `[images]` config.
#[derive(Debug, Clone)]
pub struct ImageBackend {
    pub api: ImageApi,
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: Option<String>,
    pub size: Size,
    /// How far Draw Things may move from an input image; unset, chosen from the model.
    pub strength: Option<f64>,
    pub timeout: Duration,
}

impl ImageBackend {
    /// What the tool line says: `drawthings`, `openai/gpt-image-2.6-sunburst`.
    pub fn label(&self) -> String {
        match &self.model {
            Some(model) => format!("{}/{model}", self.api.name()),
            None => self.api.name().to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputImage {
    pub media_type: &'static str,
    pub bytes: Vec<u8>,
}

pub struct ImageRequest<'a> {
    pub prompt: &'a str,
    pub size: Size,
    pub inputs: &'a [InputImage],
}

/// The image type from the first bytes: PNG, JPEG, WebP or GIF.
pub fn media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if bytes.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

/// Width and height from a PNG header.
pub fn png_size(bytes: &[u8]) -> Option<Size> {
    if media_type(bytes) != Some("image/png") || bytes.len() < 24 {
        return None;
    }
    let number = |at: usize| {
        let mut word = [0; 4];
        word.copy_from_slice(&bytes[at..at + 4]);
        u32::from_be_bytes(word)
    };
    Some(Size {
        width: number(16),
        height: number(20),
    })
}

impl Client {
    /// Generates one image and returns its bytes. Blocks until the backend answers.
    pub fn generate_image(
        &self,
        backend: &ImageBackend,
        request: &ImageRequest,
    ) -> Result<Vec<u8>, String> {
        let strength = self.strength(backend, request);
        let call = build(backend, request, strength, seed())?;
        let answer = self.post_image(backend, &call)?;
        decode(backend.api, &answer)
    }

    /// Whether a Draw Things API server answers at `base_url`.
    pub fn finds_drawthings(&self, base_url: &str) -> bool {
        self.get_json(&options_url(base_url), None, PROBE_TIMEOUT)
            .is_some_and(|options| options.is_object())
    }

    fn strength(&self, backend: &ImageBackend, request: &ImageRequest) -> f64 {
        if backend.api != ImageApi::DrawThings || request.inputs.is_empty() {
            return 1.0;
        }
        if let Some(strength) = backend.strength {
            return strength;
        }
        let model = backend.model.clone().or_else(|| {
            self.get_json(&options_url(&backend.base_url), None, PROBE_TIMEOUT)
                .and_then(|options| options["model"].as_str().map(str::to_owned))
        });
        strength_for(model.as_deref().unwrap_or_default())
    }

    fn post_image(&self, backend: &ImageBackend, call: &Call) -> Result<Value, String> {
        let name = backend.api.name();
        let mut request = self
            .agent()
            .post(&call.url)
            .config()
            .timeout_global(Some(backend.timeout))
            .build()
            .header("content-type", "application/json");
        if let Some(key) = &backend.api_key {
            request = match backend.api {
                ImageApi::Gemini => request.header("x-goog-api-key", key),
                _ => request.header("authorization", format!("Bearer {key}")),
            };
        }
        let mut response = request
            .send(call.body.to_string())
            .map_err(|error| unreachable_hint(backend, &error))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
            .with_config()
            .limit(LARGEST_ANSWER)
            .read_to_string()
            .map_err(|error| format!("{name}: cannot read the answer: {error}"))?;
        if status != 200 {
            return Err(format!(
                "{name} answered {status}: {}",
                error_message(&text)
            ));
        }
        serde_json::from_str(&text)
            .map_err(|error| format!("{name}: the answer is not JSON: {error}"))
    }
}

fn options_url(base_url: &str) -> String {
    format!("{}/sdapi/v1/options", base_url.trim_end_matches('/'))
}

fn strength_for(model: &str) -> f64 {
    let model = model.to_lowercase();
    if EDIT_MODEL_WORDS.iter().any(|word| model.contains(word)) {
        1.0
    } else {
        PLAIN_MODEL_STRENGTH
    }
}

fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| u64::from(since.subsec_nanos()) ^ since.as_secs())
        % u64::from(u32::MAX)
}

fn unreachable_hint(backend: &ImageBackend, error: &ureq::Error) -> String {
    let name = backend.api.name();
    match backend.api {
        ImageApi::DrawThings => format!(
            "{name}: {error}; is Draw Things open with its API server on (Settings → API Server, HTTP) at {}?",
            backend.base_url
        ),
        _ => format!("{name}: {error}"),
    }
}

/// The provider's own words from an error body, or its start.
fn error_message(text: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(text).ok();
    let message = parsed.as_ref().and_then(|body| {
        body["error"]["message"]
            .as_str()
            .or_else(|| body["error"].as_str())
            .or_else(|| body["detail"].as_str())
            .or_else(|| body["message"].as_str())
            .map(str::to_owned)
    });
    message.unwrap_or_else(|| text.chars().take(300).collect())
}

#[cfg(test)]
mod tests;
