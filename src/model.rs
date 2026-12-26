use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::Agent;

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
    /// Whether an agent runs it for its parent. It cannot be resumed on its own.
    pub subagent: bool,
    pub run_active: bool,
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
            run_active: false,
        }
    }

    pub fn key(&self) -> SessionKey {
        SessionKey {
            agent: self.agent,
            id: self.id.clone(),
        }
    }

    pub(crate) fn is_run(&self) -> bool {
        crate::runs::stem(&self.id).is_some()
    }

    pub(crate) fn step_preview(&self) -> bool {
        self.is_run()
            || (self.agent == Agent::Claude && self.subagent)
            || (self.agent == Agent::Codex && self.parent.is_some())
    }

    pub fn messages(&self) -> Vec<Message> {
        self.agent.preview(self).unwrap_or_default()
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
