use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub(crate) fn format(self) -> &'static crate::transcript::Format {
        match self {
            Self::Claude => &crate::claude::FORMAT,
            Self::Codex => &crate::codex::FORMAT,
        }
    }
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
    /// The file that holds the messages.
    pub transcript: Option<PathBuf>,
    /// The conversation this one was forked from or started by.
    pub parent: Option<SessionKey>,
    /// Whether this is a Claude Code subagent, which cannot be resumed on its own.
    pub subagent: bool,
}

impl Conversation {
    pub fn new(agent: Agent, id: &str) -> Self {
        Self {
            agent,
            id: id.to_owned(),
            folder: PathBuf::new(),
            native_title: None,
            agent_title: None,
            first_message: None,
            created_at_ms: 0,
            updated_at_ms: 0,
            transcript: None,
            parent: None,
            subagent: false,
        }
    }

    pub fn key(&self) -> SessionKey {
        SessionKey {
            agent: self.agent,
            id: self.id.clone(),
        }
    }

    /// The most recent messages, oldest first.
    pub fn messages(&self) -> Vec<Message> {
        let read = |path| crate::transcript::preview(path, self.agent.format(), self).ok();
        self.transcript
            .as_deref()
            .and_then(read)
            .unwrap_or_default()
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
