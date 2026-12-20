//! The media layer: which generation tools the model gets, decided by what the chosen backends
//! can really make, and what an approval says about their cost.

use std::fmt::Write;
use std::sync::Arc;

use serde_json::Value;
use wick_wire::media::price_label;
use wick_wire::{ImageBackend, MediaKind, ToolSpec, VideoBackend};

use crate::{ToolContext, image, video};

/// The backends found for this session. A kind without one is left out with a note.
#[derive(Debug, Default)]
pub struct Media {
    pub image: Option<Arc<ImageBackend>>,
    pub video: Option<Arc<VideoBackend>>,
    /// Why a kind is missing, for `/status`: `image via openai — no key: wick login openai`.
    pub notes: Vec<String>,
}

impl Media {
    /// The generation tools to offer: one per kind some backend can make.
    pub fn specs(&self) -> Vec<ToolSpec> {
        let mut specs = Vec::new();
        specs.extend(self.image.as_deref().map(image::spec));
        specs.extend(self.video.as_deref().map(video::spec));
        specs
    }

    /// `image  openai/gpt-image-2 · $0.040/image`, one line per kind, then the notes.
    pub fn status_lines(&self) -> Vec<String> {
        let image = self
            .image
            .as_deref()
            .map(|backend| with_price(backend.label(), backend.price, MediaKind::Image));
        let video = self
            .video
            .as_deref()
            .map(|backend| with_price(backend.label(), backend.price, MediaKind::Video));
        image
            .map(|line| format!("image via {line}"))
            .into_iter()
            .chain(video.map(|line| format!("video via {line}")))
            .chain(self.notes.iter().cloned())
            .collect()
    }
}

pub fn is_media_tool(name: &str) -> bool {
    name == image::NAME || name == video::NAME
}

/// What a generation call costs and where it runs, for the approval line: `openai/gpt-image-2
/// · $0.040/image`, `openrouter/google/veo-3.1 · $0.40/s, about $3.20`.
pub fn approval_note(tool: &str, arguments: &Value, context: &ToolContext) -> Option<String> {
    let media = context.media.get()?;
    if tool == image::NAME {
        let backend = media.image.as_deref()?;
        return Some(with_price(backend.label(), backend.price, MediaKind::Image));
    }
    if tool != video::NAME {
        return None;
    }
    let backend = media.video.as_deref()?;
    let mut note = with_price(backend.label(), backend.price, MediaKind::Video);
    let seconds = arguments["seconds"]
        .as_u64()
        .or(backend.seconds.map(u64::from));
    if let (Some(price), Some(seconds)) = (backend.price, seconds) {
        let _ = write!(note, ", about ${:.2}", price * seconds as f64);
    }
    Some(note)
}

fn with_price(label: String, price: Option<f64>, kind: MediaKind) -> String {
    match price {
        Some(price) => format!("{label} · {}", price_label(price, kind)),
        None => label,
    }
}
