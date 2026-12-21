//! Agent loop and the event bus between the agent and the interface.

pub mod bus;
pub mod cache;
pub mod environment;
pub mod hooks;
pub mod permissions;
mod redact;
pub mod rules;
pub mod session;
pub mod turn;

pub use turn::compact::{Compaction, Masked};
pub use turn::loops::LoopLimits;
pub use turn::{
    Agent, ContextBudget, Host, ModelTarget, ToolReply, ToolRunner, TurnEnd, summary, summary_in,
};
