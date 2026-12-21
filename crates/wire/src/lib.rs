//! Model wire protocols reduced to one message and event model.

pub mod chat;
mod client;
mod errors;
mod event;
#[cfg(any(test, feature = "fake-server"))]
pub mod fake_server;
mod gate;
pub mod images;
mod local;
pub mod media;
mod message;
mod prefix;
mod reasoning;
mod sse;
pub mod tls;
pub mod video;
pub mod windows;

pub use client::{Client, Endpoint};
pub use event::{StopReason, StreamEvent, Usage, WireError};
pub use gate::{Priority, RequestGate};
pub use images::{ImageBackend, ImageRequest, InputImage, Size};
pub use local::{LocalServer, ModelEntry, ModelFacts, is_local};
pub use media::{MediaApi, MediaKind, MediaModel, MediaModels};
pub use message::{BlobRef, ContentBlock, Message, Role, ToolSpec, joined_text};
pub use prefix::{PrefixChange, PromptPrint};
pub use reasoning::{Effort, ReasoningField};
pub use video::{Video, VideoBackend, VideoRequest};
