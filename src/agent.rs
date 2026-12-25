//! The agents that sheepdg knows. A new one is a line in `agents!`, which
//! names what the rest of the program asks about an agent.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};

use crate::{
    error::Result,
    transcript::{Format, Transcripts},
    usage::Usage,
    Conversation, Paths,
};

const INCOGNITO: &str = "-incognito";

pub(crate) struct Spec {
    /// Its label on terminals and its key in saved files. With `-incognito`
    /// added, the command that starts it without keeping a history.
    pub id: &'static str,
    pub name: &'static str,
    pub start: &'static [&'static str],
    /// The option that chooses the ID of a new conversation.
    pub id_option: Option<&'static str>,
    /// Continues the conversation whose ID follows.
    pub resume: &'static [&'static str],
    /// Its folder below the home folder, and the variable that moves it.
    pub home: (&'static str, &'static str),
    /// The folders below its own that hold conversations.
    pub folders: &'static [&'static str],
    pub list: fn(&Path, &mut Transcripts) -> Result<Vec<Arc<Conversation>>>,
    pub format: Format,
    /// Deletes a conversation whose ID has been checked.
    pub delete: fn(&Path, &str) -> Result<()>,
    pub usage: fn(&Path) -> Usage,
}

macro_rules! agents {
    ($($agent:ident => $spec:expr,)*) => {
        #[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
        pub enum Agent {
            $($agent,)*
        }

        impl Agent {
            pub const ALL: &'static [Self] = &[$(Self::$agent,)*];

            pub(crate) fn spec(self) -> &'static Spec {
                match self {
                    $(Self::$agent => $spec,)*
                }
            }
        }
    };
}

agents! {
    Claude => &crate::claude::SPEC,
    Codex => &crate::codex::SPEC,
}

impl Agent {
    fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|agent| agent.spec().id == id)
    }

    pub fn name(self) -> &'static str {
        self.spec().name
    }

    pub(crate) fn incognito_label(self) -> String {
        format!("{}{INCOGNITO}", self.spec().id)
    }

    /// The agent that a terminal's label names, and whether it is incognito.
    pub(crate) fn from_label(label: &str) -> Option<(Self, bool)> {
        match label.strip_suffix(INCOGNITO) {
            Some(id) => Some((Self::from_id(id)?, true)),
            None => Some((Self::from_id(label)?, false)),
        }
    }

    pub(crate) fn conversations(
        self,
        paths: &Paths,
        known: &mut Transcripts,
    ) -> Result<Vec<Arc<Conversation>>> {
        (self.spec().list)(paths.agent_home(self), known)
    }
}

/// Reads the conversations of all agents, ordered by agent and ID.
pub fn read_conversations(
    paths: &Paths,
    known: &mut BTreeMap<Agent, Transcripts>,
) -> Result<Vec<Arc<Conversation>>> {
    let mut rows = Vec::new();
    for &agent in Agent::ALL {
        rows.extend(agent.conversations(paths, known.entry(agent).or_default())?);
    }
    crate::catalog::release_scan_pages();
    Ok(rows)
}

/// The folders whose files `read_conversations` reads.
pub(crate) fn conversation_folders(paths: &Paths) -> impl Iterator<Item = PathBuf> + '_ {
    Agent::ALL.iter().flat_map(|&agent| {
        let home = paths.agent_home(agent);
        agent.spec().folders.iter().map(move |name| home.join(name))
    })
}

impl Serialize for Agent {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(self.spec().id)
    }
}

impl<'de> Deserialize<'de> for Agent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Self::from_id(&id).ok_or_else(|| D::Error::custom(format!("unknown agent `{id}`")))
    }
}
