//! The agents that sheepdg knows. A new one is a line in `agents!`. If
//! sheepdg can read its conversations, its file says how.

use std::{
    collections::BTreeMap,
    env,
    path::{Path, PathBuf},
    sync::Arc,
};

use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};

use crate::{
    claude, codebuddy, codex, database,
    error::Result,
    i18n::{explain, text},
    pi, qwen,
    transcript::{self, Format, Transcripts},
    usage::Usage,
    Conversation, Message, Paths,
};

const INCOGNITO: &str = "-incognito";

pub(crate) struct Spec {
    /// Its label on terminals and its key in saved files. With `-incognito`
    /// added, the command that starts it without keeping a history.
    pub id: &'static str,
    pub name: &'static str,
    pub start: &'static [&'static str],
    /// `None` if its conversations are only known while they run.
    pub history: Option<History>,
    pub usage: Option<fn(&Path) -> Usage>,
}

/// Where an agent keeps its conversations, and what can be done with them.
pub(crate) struct History {
    /// The option that chooses the ID of a new conversation.
    pub id_option: Option<&'static str>,
    /// Continues the conversation whose ID, or file, follows.
    pub resume: &'static [&'static str],
    pub resumes_file: bool,
    /// Its folder below the home folder, and the variable that moves it.
    pub home: (&'static str, Option<&'static str>),
    pub source: Source,
    /// Deletes a conversation whose ID has been checked. Without it, sheepdg
    /// only hides what is in the trash.
    pub delete: Option<fn(&Path, &str) -> Result<()>>,
}

pub(crate) enum Source {
    /// One file for each conversation, in these folders below the agent's own.
    Files {
        // Only the Linux watcher reads these folders.
        #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
        folders: &'static [&'static str],
        list: ListFiles,
        format: Format,
    },
    Database(database::Queries),
}

type ListFiles = fn(Agent, &Format, &Path, &mut Transcripts) -> Result<Vec<Arc<Conversation>>>;

impl Spec {
    const fn start_only(
        id: &'static str,
        name: &'static str,
        start: &'static [&'static str],
    ) -> Self {
        Self {
            id,
            name,
            start,
            history: None,
            usage: None,
        }
    }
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
                    $(Self::$agent => {
                        const SPEC: &Spec = &$spec;
                        SPEC
                    })*
                }
            }
        }
    };
}

agents! {
    Claude => claude::SPEC,
    Codex => codex::SPEC,
    OpenCode => database::OPENCODE,
    OpenCode2 => database::OPENCODE_2,
    Gemini => Spec::start_only("gemini", "Gemini", &["gemini"]),
    Copilot => Spec::start_only("copilot", "GitHub Copilot", &["copilot"]),
    Cursor => Spec::start_only("cursor", "Cursor", &["cursor-agent"]),
    Qwen => qwen::SPEC,
    Aider => Spec::start_only("aider", "Aider", &["aider"]),
    Amp => Spec::start_only("amp", "Amp", &["amp"]),
    Ante => Spec::start_only("ante", "Ante", &["ante"]),
    Antigravity => Spec::start_only("antigravity", "Antigravity", &["agy"]),
    Auggie => Spec::start_only("aug", "Auggie", &["auggie"]),
    Autohand => Spec::start_only("autohand", "Autohand", &["autohand"]),
    Cline => Spec::start_only("cline", "Cline", &["cline"]),
    CodeBuddy => codebuddy::SPEC,
    Codebuff => Spec::start_only("codebuff", "Codebuff", &["codebuff"]),
    CommandCode => Spec::start_only("command-code", "Command Code", &["command-code"]),
    Continue => Spec::start_only("continue", "Continue", &["cn"]),
    Crush => Spec::start_only("crush", "Crush", &["crush"]),
    Devin => database::DEVIN,
    Droid => Spec::start_only("droid", "Droid", &["droid"]),
    Dsh => Spec::start_only("dsh", "DSH", &["dsh-tui", "."]),
    Freebuff => Spec::start_only("freebuff", "Freebuff", &["freebuff"]),
    Goose => Spec::start_only("goose", "Goose", &["goose"]),
    Grok => Spec::start_only("grok", "Grok", &["grok"]),
    Hermes => Spec::start_only("hermes", "Hermes", &["hermes", "--tui"]),
    Jcode => Spec::start_only("jcode", "Jcode", &["jcode"]),
    Kilo => database::KILO,
    Kimi => Spec::start_only("kimi", "Kimi", &["kimi"]),
    Kiro => Spec::start_only("kiro", "Kiro", &["kiro-cli", "chat", "--tui"]),
    Mimo => database::MIMO,
    MiniMax => Spec::start_only("minimax-code", "MiniMax Code", &["mcode"]),
    MistralVibe => Spec::start_only("mistral-vibe", "Mistral Vibe", &["vibe"]),
    Muse => Spec::start_only("muse", "Muse", &["muse"]),
    Omp => pi::OMP,
    OpenClaude => Spec::start_only("openclaude", "OpenClaude", &["openclaude"]),
    OpenClaw => Spec::start_only("openclaw", "OpenClaw", &["openclaw"]),
    Pi => pi::PI,
    Prime => pi::PRIME,
    Qoder => claude::QODER,
    QoderCn => claude::QODER_CN,
    Reasonix => Spec::start_only("reasonix", "Reasonix", &["reasonix"]),
    Rovo => Spec::start_only("rovo", "Rovo Dev", &["acli", "rovodev", "run"]),
    Trae => Spec::start_only("trae", "Trae", &["traecli"]),
    Zcode => database::ZCODE,
}

impl Agent {
    /// Those with an incognito command. They are always offered.
    pub(crate) const MAIN: [Self; 2] = [Self::Claude, Self::Codex];

    /// The other agents whose command is in one of these folders, which are
    /// written like `PATH`.
    pub fn installed(path: &std::ffi::OsStr) -> Vec<Self> {
        let folders: Vec<_> = env::split_paths(path).collect();
        let others = Self::ALL.iter().filter(|agent| !Self::MAIN.contains(agent));
        others
            .copied()
            .filter(|agent| {
                let command = agent.spec().start[0];
                folders.iter().any(|folder| folder.join(command).is_file())
            })
            .collect()
    }

    fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|agent| agent.spec().id == id)
    }

    pub fn name(self) -> &'static str {
        self.spec().name
    }

    pub(crate) fn history(self) -> Option<&'static History> {
        self.spec().history.as_ref()
    }

    /// Whether sheepdg can delete its conversations.
    pub(crate) fn deletes(self) -> bool {
        self.history()
            .is_some_and(|history| history.delete.is_some())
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
        let Some(history) = self.history() else {
            return Ok(Vec::new());
        };
        let home = paths.agent_home(self);
        match &history.source {
            Source::Files { list, format, .. } => list(self, format, home, known),
            Source::Database(queries) => queries.list(self, home, known),
        }
    }

    pub(crate) fn preview_page(
        self,
        row: &Conversation,
        from: transcript::PreviewFrom,
    ) -> Option<transcript::PreviewPage> {
        let path = row.transcript.as_ref()?;
        if row.is_run() {
            return crate::runs::preview(path, from).ok();
        }
        match &self.history()?.source {
            Source::Files { format, .. } => transcript::preview_page(path, format, row, from).ok(),
            Source::Database(queries) => queries.preview_page(path, &row.id, from).ok(),
        }
    }

    /// The most recent messages, oldest first.
    pub(crate) fn preview(self, row: &Conversation) -> Option<Vec<Message>> {
        let path = row.transcript.as_ref()?;
        if row.is_run() {
            let page = crate::runs::preview(path, transcript::PreviewFrom::Latest).ok()?;
            return Some(
                page.task
                    .into_iter()
                    .map(|text| Message {
                        role: crate::Role::User,
                        text,
                    })
                    .chain(page.entries.into_iter().filter_map(|entry| match entry {
                        transcript::PreviewEntry::Message(message) => Some(message),
                        transcript::PreviewEntry::Tool(_) => None,
                    }))
                    .collect(),
            );
        }
        match &self.history()?.source {
            Source::Files { format, .. } => transcript::preview(path, format, row).ok(),
            Source::Database(queries) => queries.preview(path, &row.id).ok(),
        }
    }
}

/// Reads native conversations and run records, ordered by agent and ID.
///
/// Only a failure of the main agents is an error. Another agent can change its
/// files at any time, so it keeps its last rows and records the problem.
pub fn read_conversations(
    paths: &Paths,
    known: &mut BTreeMap<Agent, Transcripts>,
) -> Result<Vec<Arc<Conversation>>> {
    let mut rows = Vec::new();
    for &agent in Agent::ALL {
        let known = known.entry(agent).or_default();
        let read = agent.conversations(paths, known);
        if Agent::MAIN.contains(&agent) {
            rows.extend(read?);
            continue;
        }
        known.problem = match read {
            Ok(read) => {
                known.last = read;
                None
            }
            Err(error) => Some(text::agent_unreadable(agent.name(), explain(&error)).get()),
        };
        rows.extend(known.last.iter().cloned());
    }
    let runs = crate::runs::list(paths, Some(crate::now_ms()))?;
    if !runs.is_empty() {
        rows.extend(runs);
        rows.sort_unstable_by(|a, b| (a.agent, &a.id).cmp(&(b.agent, &b.id)));
    }
    crate::catalog::release_scan_pages();
    Ok(rows)
}

/// The folders whose files `read_conversations` reads: those to watch
/// themselves, and those to watch with everything below them.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn watched_folders(paths: &Paths) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut homes, mut nested) = (Vec::new(), Vec::new());
    for &agent in Agent::ALL {
        let Some(history) = agent.history() else {
            continue;
        };
        let home = paths.agent_home(agent);
        // Waiting for a missing folder means watching the home folder, where
        // much else happens. Without that, a new agent is noticed later.
        if !Agent::MAIN.contains(&agent) && !home.is_dir() {
            continue;
        }
        homes.push(home.to_owned());
        if let Source::Files { folders, .. } = &history.source {
            nested.extend(folders.iter().map(|name| home.join(name)));
        }
    }
    (homes, nested)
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
