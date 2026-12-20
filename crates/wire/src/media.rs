//! What a media model can make: known from its name for `OpenAI`, Gemini and Draw Things, asked
//! from the model lists of `OpenRouter`. The lists are small JSON reads, safe to cache for a day.

use std::fmt::Write;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Client;

const LIST_TIMEOUT: Duration = Duration::from_secs(8);
const GEMINI_PAGES: usize = 5;

/// What a generation tool makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MediaKind {
    Image,
    Video,
}

impl MediaKind {
    pub const ALL: [Self; 2] = [Self::Image, Self::Video];

    pub fn name(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.name() == name)
    }

    /// How the price of one unit reads: per image, per second of video.
    pub fn price_unit(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "s",
        }
    }
}

/// The HTTP API a media model is reached through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaApi {
    OpenAi,
    OpenRouter,
    Gemini,
    DrawThings,
}

impl MediaApi {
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

    /// The model tried first when none is set. Draw Things uses the model loaded in the app;
    /// `OpenRouter` has too many to guess one.
    pub fn default_model(self, kind: MediaKind) -> Option<&'static str> {
        match (self, kind) {
            (Self::OpenAi, MediaKind::Image) => Some("gpt-image-2.6-sunburst"),
            (Self::Gemini, MediaKind::Image) => Some("gemini-3.1-flash-image"),
            (Self::Gemini, MediaKind::Video) => Some("gemini-omni-1.2-flash"),
            _ => None,
        }
    }

    pub fn needs_key(self) -> bool {
        self != Self::DrawThings
    }

    /// Whether `model` makes `kind`, judged by its family name; `None` when only the provider's
    /// model list can tell. The Sora video API of `OpenAI` and Veo 3 on the Gemini API were shut
    /// down in 2026, so neither counts as video.
    pub fn makes_by_name(self, model: &str, kind: MediaKind) -> Option<bool> {
        let model = model.to_ascii_lowercase();
        let model = model.trim_start_matches("models/");
        match (self, kind) {
            (Self::DrawThings, kind) => Some(kind == MediaKind::Image),
            (Self::OpenAi, MediaKind::Image) => Some(
                ["gpt-image", "chatgpt-image", "dall-e"]
                    .iter()
                    .any(|family| model.starts_with(family)),
            ),
            (Self::OpenAi, MediaKind::Video) => Some(false),
            (Self::Gemini, MediaKind::Image) => Some(
                model.starts_with("gemini")
                    && (model.contains("-image") || model.contains("nano-banana")),
            ),
            (Self::Gemini, MediaKind::Video) => Some(model.starts_with("gemini-omni")),
            (Self::OpenRouter, _) => None,
        }
    }
}

/// A model from a provider's list, with its price per unit when the list gives one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaModel {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<f64>,
}

/// The image and video models a provider offers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaModels {
    pub image: Vec<MediaModel>,
    pub video: Vec<MediaModel>,
}

impl MediaModels {
    pub fn of(&self, kind: MediaKind) -> &[MediaModel] {
        match kind {
            MediaKind::Image => &self.image,
            MediaKind::Video => &self.video,
        }
    }

    pub fn find(&self, kind: MediaKind, model: &str) -> Option<&MediaModel> {
        self.of(kind).iter().find(|listed| listed.id == model)
    }

    /// The default model when the provider lists it, else the last of the family by name,
    /// which is usually the newest.
    pub fn pick(&self, api: MediaApi, kind: MediaKind) -> Option<&MediaModel> {
        let listed = self.of(kind);
        api.default_model(kind)
            .and_then(|default| listed.iter().find(|model| model.id == default))
            .or_else(|| listed.iter().max_by(|left, right| left.id.cmp(&right.id)))
    }
}

/// Published prices for the built-in defaults, in dollars per image or per second of 720p video.
const KNOWN_PRICES: &[(&str, f64)] = &[
    ("gemini-3.1-flash-image", 0.067),
    ("gemini-3.1-flash-lite-image", 0.0336),
    ("gemini-3-pro-image", 0.134),
    ("gemini-nano-banana-3", 0.0336),
    ("gemini-2.5-flash-image", 0.039),
    ("gemini-omni-1.2-flash", 0.07),
];

pub fn known_price(model: &str) -> Option<f64> {
    KNOWN_PRICES
        .iter()
        .find(|(name, _)| *name == model)
        .map(|(_, price)| *price)
}

/// `$0.07/s`, `$0.039/image`.
pub fn price_label(price: f64, kind: MediaKind) -> String {
    let digits = if price >= 0.1 { 2 } else { 3 };
    format!("${price:.digits$}/{}", kind.price_unit())
}

/// Sends the key the way `api` expects it.
pub(crate) fn authorized<Body>(
    request: ureq::RequestBuilder<Body>,
    api: MediaApi,
    key: Option<&str>,
) -> ureq::RequestBuilder<Body> {
    match (key, api) {
        (None, _) => request,
        (Some(key), MediaApi::Gemini) => request.header("x-goog-api-key", key),
        (Some(key), _) => request.header("authorization", format!("Bearer {key}")),
    }
}

/// The provider's own words from an error body, or its start.
pub(crate) fn error_message(text: &str) -> String {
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

impl Client {
    /// The image and video models `api` offers at `base_url`. Draw Things has no list.
    pub fn list_media_models(
        &self,
        api: MediaApi,
        base_url: &str,
        key: Option<&str>,
    ) -> Result<MediaModels, String> {
        let base = base_url.trim_end_matches('/');
        match api {
            MediaApi::OpenRouter => Ok(MediaModels {
                image: ids(
                    &self.media_get(&format!("{base}/models?output_modalities=image"), api, key)?["data"],
                    "id",
                ),
                video: openrouter_videos(&self.media_get(
                    &format!("{base}/videos/models"),
                    api,
                    key,
                )?),
            }),
            MediaApi::OpenAi => {
                let listed = ids(
                    &self.media_get(&format!("{base}/models"), api, key)?["data"],
                    "id",
                );
                Ok(by_family(api, listed))
            }
            MediaApi::Gemini => Ok(by_family(api, self.gemini_models(base, key)?)),
            MediaApi::DrawThings => Ok(MediaModels::default()),
        }
    }

    fn gemini_models(&self, base: &str, key: Option<&str>) -> Result<Vec<MediaModel>, String> {
        let mut models = Vec::new();
        let mut token = String::new();
        for _ in 0..GEMINI_PAGES {
            let mut url = format!("{base}/models?pageSize=1000");
            if !token.is_empty() {
                let _ = write!(url, "&pageToken={token}");
            }
            let page = self.media_get(&url, MediaApi::Gemini, key)?;
            models.extend(ids(&page["models"], "name"));
            match page["nextPageToken"].as_str() {
                Some(next) if !next.is_empty() => next.clone_into(&mut token),
                _ => break,
            }
        }
        Ok(models)
    }

    /// A JSON GET; any status but 200 is an error with the provider's words.
    pub(crate) fn media_get(
        &self,
        url: &str,
        api: MediaApi,
        key: Option<&str>,
    ) -> Result<Value, String> {
        let name = api.name();
        let request = self
            .agent()
            .get(url)
            .config()
            .timeout_global(Some(LIST_TIMEOUT))
            .build();
        let mut response = authorized(request, api, key)
            .call()
            .map_err(|error| format!("{name}: {error}"))?;
        let status = response.status().as_u16();
        let text = response
            .body_mut()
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

fn ids(list: &Value, field: &str) -> Vec<MediaModel> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| model[field].as_str())
        .map(|id| MediaModel {
            id: id.trim_start_matches("models/").to_owned(),
            price: known_price(id.trim_start_matches("models/")),
        })
        .collect()
}

fn by_family(api: MediaApi, listed: Vec<MediaModel>) -> MediaModels {
    let mut models = MediaModels::default();
    for model in listed {
        if api.makes_by_name(&model.id, MediaKind::Video) == Some(true) {
            models.video.push(model);
        } else if api.makes_by_name(&model.id, MediaKind::Image) == Some(true) {
            models.image.push(model);
        }
    }
    models
}

/// Video models with their price per second of output.
fn openrouter_videos(answer: &Value) -> Vec<MediaModel> {
    answer["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|listed| {
            Some(MediaModel {
                id: listed["id"].as_str()?.to_owned(),
                price: price_per_second(&listed["pricing_skus"]),
            })
        })
        .collect()
}

/// The SKUs name their unit and tier: `duration_seconds_720p`, `video_output_seconds`,
/// `cents_per_second_output_low_720p`, `video_tokens`. The price per second of output at 720p
/// is taken, else at no named resolution, else the lowest; inputs, references and token prices
/// are not per second of video and are skipped. `cents` keys are in cents.
fn price_per_second(skus: &Value) -> Option<f64> {
    let output: Vec<(&str, f64)> = skus
        .as_object()?
        .iter()
        .filter(|(key, _)| {
            key.contains("second") && !key.contains("input") && !key.contains("reference")
        })
        .filter_map(|(key, value)| {
            let price = number(value)?;
            Some((
                key.as_str(),
                if key.contains("cents") {
                    price / 100.0
                } else {
                    price
                },
            ))
        })
        .collect();
    let lowest = |wanted: &dyn Fn(&str) -> bool| {
        output
            .iter()
            .filter(|(key, _)| wanted(key))
            .map(|(_, price)| *price)
            .min_by(f64::total_cmp)
    };
    let tiers = ["480p", "720p", "1080p", "2k", "4k"];
    lowest(&|key| key.contains("720p"))
        .or_else(|| lowest(&|key| !tiers.iter().any(|tier| key.contains(tier))))
        .or_else(|| lowest(&|_| true))
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
}

#[cfg(test)]
mod tests;
