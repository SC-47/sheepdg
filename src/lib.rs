//! Conversation catalog and terminal interface for sheepdg.

mod claude;
mod codex;
mod description;
mod model;
mod search;
mod source;
mod worker;

pub use claude::read_claude;
pub use codex::read_codex;
pub use model::{Agent, Conversation, Message, Role, SessionKey};

pub mod error;
pub mod i18n;
mod platform_paths;
mod settings;
mod store;

pub use i18n::Language;
pub use platform_paths::canonicalize;
pub use settings::{CleanupConfig, Config, Paths};
pub use store::{State, Store};

mod catalog;
mod hc;
pub mod reload;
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
