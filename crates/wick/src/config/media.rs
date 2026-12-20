//! `[media]` and the older `[images]`.

use serde::Deserialize;

/// `[images]`, the first form of `[media] image`. Keys come from `wick login PROVIDER` or the
/// provider's usual environment variable, as for models.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct ImageConfig {
    /// `openai`, `openrouter`, `gemini`, `drawthings` or `off`; unset, a Draw Things app with
    /// its API server on is used when it answers.
    pub provider: Option<String>,
    pub model: Option<String>,
    /// `WIDTHxHEIGHT` when the model does not ask for one; 1024x1024 unless set.
    pub size: Option<String>,
    pub base_url: Option<String>,
    /// Draw Things img2img strength; unset, 1.0 for edit models such as Flux Klein, else 0.8.
    pub strength: Option<f64>,
    pub timeout_secs: Option<u64>,
}

/// `[media]`: the models behind `image_generate` and `video_generate`. Each tool is offered only
/// when its model is known to make that kind: by model family for `OpenAI` (`gpt-image-*`) and
/// Gemini (`gemini-*-image`, `gemini-omni-*`), by the model lists of `OpenRouter`, checked in the
/// background and kept for a day in the state folder. Draw Things makes images only, local chat
/// servers nothing. A kind that cannot be offered, for a missing key or a failed check, is left
/// out with one line in `/status`, never an error at startup.
///
/// ```toml
/// [media]
/// image = "openai/gpt-image-2"          # or "drawthings", "gemini", "off"
/// video = "openrouter/google/veo-3.1"   # or "gemini/gemini-omni-1.2-flash", "off"
/// capabilities = ["video"]               # trust the chosen models for these kinds unchecked
///
/// [media.video]                          # a table instead of the string, with options
/// model = "openrouter/google/veo-3.1"
/// seconds = 8
/// max_wait_secs = 900
/// ```
///
/// Unset, a kind comes from `[images]` for images, then from the chat provider when the chat
/// model itself makes that kind, or for images when the chat key reaches the default or newest
/// image model of `OpenAI` or Gemini, then for images from a Draw Things app with its API
/// server on. Videos cost dollars each, so a video model is never picked unnamed.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MediaConfig {
    pub image: Option<MediaChoice>,
    pub video: Option<MediaChoice>,
    /// `image`, `video`: kinds the chosen models are trusted to make without a check.
    pub capabilities: Vec<String>,
}

/// `"provider/model"`, `"provider"` for its default model, `"drawthings"`, `"off"`, or a table.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum MediaChoice {
    Name(String),
    Table(MediaOptions),
}

/// `[media.image]` and `[media.video]`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct MediaOptions {
    /// As the string form: `"provider/model"`, `"drawthings"` or `"off"`.
    pub model: Option<String>,
    pub base_url: Option<String>,
    /// `WIDTHxHEIGHT` when the model does not ask for one; images default to 1024x1024, videos
    /// to the model's own default.
    pub size: Option<String>,
    /// Video length when the model does not ask for one; unset, the model's default.
    pub seconds: Option<u32>,
    /// Draw Things img2img strength; unset, 1.0 for edit models such as Flux Klein, else 0.8.
    pub strength: Option<f64>,
    /// How long one image request may take; 600 unless set.
    pub timeout_secs: Option<u64>,
    /// How long to wait for one video, start to download; 900 unless set. Past it the job is
    /// cancelled where the API allows it.
    pub max_wait_secs: Option<u64>,
    /// Dollars per image or per second of video, shown when asking; over what wick knows.
    pub price: Option<f64>,
}

impl MediaChoice {
    pub fn options(&self) -> MediaOptions {
        match self {
            Self::Name(name) => MediaOptions {
                model: Some(name.clone()),
                ..MediaOptions::default()
            },
            Self::Table(options) => options.clone(),
        }
    }
}

impl ImageConfig {
    /// The section as `[media.image]` options, when it names a provider.
    pub fn as_options(&self) -> Option<MediaOptions> {
        let provider = self.provider.as_deref()?;
        let model = match &self.model {
            Some(model) if provider != "off" => format!("{provider}/{model}"),
            _ => provider.to_owned(),
        };
        Some(MediaOptions {
            model: Some(model),
            base_url: self.base_url.clone(),
            size: self.size.clone(),
            strength: self.strength,
            timeout_secs: self.timeout_secs,
            ..MediaOptions::default()
        })
    }
}
