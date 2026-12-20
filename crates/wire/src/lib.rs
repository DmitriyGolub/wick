//! Model wire protocols reduced to one message and event model.

pub mod chat;
pub mod client;
mod errors;
pub mod event;
#[cfg(any(test, feature = "fake-server"))]
pub mod fake_server;
pub mod gate;
pub mod images;
pub mod local;
pub mod media;
pub mod message;
pub mod prefix;
pub mod reasoning;
pub mod sse;
pub mod video;
pub mod windows;

pub use client::{Client, Endpoint};
pub use event::{StopReason, StreamEvent, Usage, WireError};
pub use gate::RequestGate;
pub use images::{ImageBackend, ImageRequest, InputImage, Size};
pub use local::{LocalServer, ModelEntry, ModelFacts};
pub use media::{MediaApi, MediaKind, MediaModel, MediaModels};
pub use message::{BlobRef, ContentBlock, Message, Role, ToolSpec};
pub use prefix::{PrefixChange, PromptPrint};
pub use reasoning::{Effort, ReasoningField};
pub use video::{Video, VideoBackend, VideoRequest};
