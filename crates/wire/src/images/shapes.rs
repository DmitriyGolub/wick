//! The request body and the answer of each image backend.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::{ImageBackend, ImageRequest, InputImage, Size};
use crate::media::{MediaApi, MediaKind};

const OPENROUTER_RATIOS: &[&str] = &[
    "1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "9:21", "21:9",
];
const GEMINI_RATIOS: &[&str] = &[
    "1:1", "2:3", "3:2", "3:4", "4:3", "4:5", "5:4", "9:16", "16:9", "21:9",
];
/// Draw Things wants sides in steps of 64 pixels.
const DRAWTHINGS_STEP: u32 = 64;

/// A request ready to send: the address and the JSON body.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub url: String,
    pub body: Value,
}

/// The call for `request`. `strength` and `seed` matter only to Draw Things.
pub fn build(
    backend: &ImageBackend,
    request: &ImageRequest,
    strength: f64,
    seed: u64,
) -> Result<Call, String> {
    let base = backend.base_url.trim_end_matches('/');
    let model = backend.model.clone().or_else(|| {
        backend
            .api
            .default_model(MediaKind::Image)
            .map(str::to_owned)
    });
    let needs_model = || {
        format!(
            "set the image model in [images] model = \"…\" for {}",
            backend.api.name()
        )
    };
    match backend.api {
        MediaApi::OpenAi => Ok(openai(base, &model.ok_or_else(needs_model)?, request)),
        MediaApi::OpenRouter => Ok(openrouter(base, &model.ok_or_else(needs_model)?, request)),
        MediaApi::Gemini => Ok(gemini(base, &model.ok_or_else(needs_model)?, request)),
        MediaApi::DrawThings => drawthings(base, model.as_deref(), request, strength, seed),
    }
}

fn data_url(image: &InputImage) -> String {
    format!(
        "data:{};base64,{}",
        image.media_type,
        STANDARD.encode(&image.bytes)
    )
}

fn openai(base: &str, model: &str, request: &ImageRequest) -> Call {
    let mut body = json!({
        "model": model,
        "prompt": request.prompt,
        "size": request.size.to_string(),
        "n": 1,
    });
    if request.inputs.is_empty() {
        return Call {
            url: format!("{base}/images/generations"),
            body,
        };
    }
    body["images"] = request
        .inputs
        .iter()
        .map(|image| json!({"image_url": data_url(image)}))
        .collect();
    Call {
        url: format!("{base}/images/edits"),
        body,
    }
}

fn openrouter(base: &str, model: &str, request: &ImageRequest) -> Call {
    let mut body = json!({
        "model": model,
        "prompt": request.prompt,
        "n": 1,
        "aspect_ratio": nearest_ratio(request.size, OPENROUTER_RATIOS),
        "resolution": openrouter_resolution(request.size),
    });
    if !request.inputs.is_empty() {
        body["input_references"] = request
            .inputs
            .iter()
            .map(|image| json!({"type": "image_url", "image_url": {"url": data_url(image)}}))
            .collect();
    }
    Call {
        url: format!("{base}/images"),
        body,
    }
}

fn gemini(base: &str, model: &str, request: &ImageRequest) -> Call {
    let mut parts = vec![json!({"text": request.prompt})];
    parts.extend(request.inputs.iter().map(|image| {
        json!({"inlineData": {"mimeType": image.media_type, "data": STANDARD.encode(&image.bytes)}})
    }));
    let image_size = match request.size.longer_side() {
        0..=1024 => "1K",
        1025..=2048 => "2K",
        _ => "4K",
    };
    Call {
        url: format!("{base}/models/{model}:generateContent"),
        body: json!({
            "contents": [{"role": "user", "parts": parts}],
            "generationConfig": {
                "responseModalities": ["IMAGE"],
                "imageConfig": {
                    "aspectRatio": nearest_ratio(request.size, GEMINI_RATIOS),
                    "imageSize": image_size,
                },
            },
        }),
    }
}

fn drawthings(
    base: &str,
    model: Option<&str>,
    request: &ImageRequest,
    strength: f64,
    seed: u64,
) -> Result<Call, String> {
    let round = |side: u32| (side.div_ceil(DRAWTHINGS_STEP) * DRAWTHINGS_STEP).max(DRAWTHINGS_STEP);
    let mut body = json!({
        "prompt": request.prompt,
        "width": round(request.size.width),
        "height": round(request.size.height),
        "seed": seed,
        "batch_count": 1,
        "strength": strength,
    });
    if let Some(model) = model {
        body["model"] = json!(model);
    }
    let endpoint = match request.inputs {
        [] => "txt2img",
        [image] => {
            body["init_images"] = json!([STANDARD.encode(&image.bytes)]);
            "img2img"
        }
        _ => return Err("drawthings edits one input image at a time".into()),
    };
    Ok(Call {
        url: format!("{base}/sdapi/v1/{endpoint}"),
        body,
    })
}

/// The listed ratio closest to the size, compared on a log scale so 2:1 and 1:2 are as far
/// from 1:1.
fn nearest_ratio(size: Size, allowed: &[&'static str]) -> &'static str {
    let wanted = (f64::from(size.width) / f64::from(size.height)).ln();
    let distance = |ratio: &str| {
        let (width, height) = ratio.split_once(':').unwrap_or(("1", "1"));
        let value = width.parse::<f64>().unwrap_or(1.0) / height.parse::<f64>().unwrap_or(1.0);
        (value.ln() - wanted).abs()
    };
    allowed
        .iter()
        .copied()
        .min_by(|left, right| distance(left).total_cmp(&distance(right)))
        .unwrap_or("1:1")
}

fn openrouter_resolution(size: Size) -> &'static str {
    match size.longer_side() {
        0..=512 => "512",
        513..=768 => "768",
        769..=1024 => "1K",
        1025..=1536 => "1.5K",
        1537..=2048 => "2K",
        _ => "4K",
    }
}

/// The image bytes from an answer, or what the backend said instead.
pub fn decode(api: MediaApi, answer: &Value) -> Result<Vec<u8>, String> {
    let name = api.name();
    let encoded = match api {
        MediaApi::OpenAi | MediaApi::OpenRouter => answer["data"][0]["b64_json"].as_str(),
        MediaApi::Gemini => gemini_image(answer),
        MediaApi::DrawThings => answer["images"][0].as_str(),
    };
    let Some(encoded) = encoded else {
        return Err(format!(
            "{name} returned no image: {}",
            refusal(api, answer)
        ));
    };
    let encoded = encoded
        .split_once(";base64,")
        .map_or(encoded, |(_, data)| data);
    STANDARD
        .decode(encoded.trim())
        .map_err(|error| format!("{name} returned an image that is not valid base64: {error}"))
}

fn gemini_image(answer: &Value) -> Option<&str> {
    answer["candidates"]
        .as_array()?
        .iter()
        .filter_map(|candidate| candidate["content"]["parts"].as_array())
        .flatten()
        .filter(|part| part["thought"] != json!(true))
        .find_map(|part| {
            part["inlineData"]["data"]
                .as_str()
                .or_else(|| part["inline_data"]["data"].as_str())
        })
}

fn refusal(api: MediaApi, answer: &Value) -> String {
    let said = match api {
        MediaApi::Gemini => answer["promptFeedback"]["blockReason"]
            .as_str()
            .or_else(|| answer["candidates"][0]["content"]["parts"][0]["text"].as_str())
            .or_else(|| answer["candidates"][0]["finishReason"].as_str()),
        MediaApi::OpenAi | MediaApi::OpenRouter => answer["data"][0]["url"]
            .as_str()
            .map(|_| "a link instead of the bytes"),
        MediaApi::DrawThings => None,
    };
    said.map_or_else(
        || answer.to_string().chars().take(200).collect(),
        str::to_owned,
    )
}
