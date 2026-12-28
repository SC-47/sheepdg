//! Conversation catalog and terminal interface for sheepdg.

mod agent;
mod claude;
mod codebuddy;
mod codex;
mod database;
mod model;
mod pi;
mod qwen;
mod transcript;
mod worker;

pub use agent::{read_conversations, Agent};
pub use model::{Conversation, Message, Role, SessionKey};

pub mod error;
pub mod i18n;
mod settings;
mod store;

pub use i18n::Language;
pub use settings::{CleanupConfig, Config, Paths, Setting, UsageCornerAgent};
pub use store::{State, Store};

mod catalog;
mod hc;
pub mod reload;
mod runs;
pub mod schedules;
mod watch;

pub use catalog::{Catalog, FolderGroup, ListedConversation};
pub use hc::{now_ms, HcClient, HcStatus, HcTerminal, Herdr, OpenedTerminal, StartTerminal};

pub mod awake;
pub mod cleanup;
pub mod stream;
pub mod trash;
pub mod tui;
pub mod usage;
