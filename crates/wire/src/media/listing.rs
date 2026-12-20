//! The models a media API offers, read from its model lists.

use std::fmt::Write;

use serde_json::Value;

use super::{MediaApi, MediaKind, MediaModel, MediaModels, known_price};
use crate::Client;

const GEMINI_PAGES: usize = 5;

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
pub(super) fn price_per_second(skus: &Value) -> Option<f64> {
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
