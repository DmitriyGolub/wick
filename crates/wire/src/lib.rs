//! Model wire protocols reduced to one message and event model.

pub mod chat;
pub mod client;
mod errors;
pub mod event;
pub mod gate;
pub mod images;
pub mod local;
pub mod message;
pub mod prefix;
pub mod reasoning;
pub mod sse;

pub use client::{Client, Endpoint};
pub use event::{StopReason, StreamEvent, Usage, WireError};
pub use gate::RequestGate;
pub use images::{ImageApi, ImageBackend, ImageRequest, InputImage, Size};
pub use local::{LocalServer, ModelFacts};
pub use message::{BlobRef, ContentBlock, Message, Role, ToolSpec};
pub use prefix::{PrefixChange, PromptPrint};
pub use reasoning::{Effort, ReasoningField};
