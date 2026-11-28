//! Data layer for the sheepdg conversation manager.

mod claude;
mod codex;
mod model;
mod source;

pub use claude::read_claude;
pub use codex::read_codex;
pub use model::{Agent, Conversation, Message, Role, SessionKey};
