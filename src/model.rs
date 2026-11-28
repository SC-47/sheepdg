use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct SessionKey {
    pub agent: Agent,
    pub id: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Message {
    pub role: Role,
    pub text: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Conversation {
    pub agent: Agent,
    pub id: String,
    pub folder: PathBuf,
    pub native_title: Option<String>,
    pub agent_title: Option<String>,
    pub first_message: Option<String>,
    /// Unix time in milliseconds.
    pub created_at_ms: i64,
    /// Unix time in milliseconds.
    pub updated_at_ms: i64,
    /// Whether the session has evidence of interaction through the agent's terminal UI.
    pub interactive: bool,
    /// The most recent visible text messages in transcript order.
    pub preview: Vec<Message>,
}

impl Conversation {
    pub fn key(&self) -> SessionKey {
        SessionKey {
            agent: self.agent,
            id: self.id.clone(),
        }
    }

    pub fn title<'a>(&'a self, rename: Option<&'a str>) -> Option<&'a str> {
        [
            rename,
            self.native_title.as_deref(),
            self.agent_title.as_deref(),
            self.first_message.as_deref(),
        ]
        .into_iter()
        .flatten()
        .find(|title| !title.trim().is_empty())
    }
}
